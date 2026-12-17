//! Search result layout and previews for the records returned by the search operation.
use super::*;
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue, ColumnKind, SearchBoardTable, TypedCell,
};
use gpui_kit::{Hsla, Image, ImageFormat, ObjectFit, StyledImage, img};
use std::collections::HashMap;
use std::sync::Arc;

pub(super) enum FilePreview {
    Loading,
    Image(Arc<Image>),
    Text(String),
    Unavailable(&'static str),
    Failed(SharedString),
}

impl GlobalSearch {
    pub(super) fn render_results(
        &self,
        rows: &[&GlobalSearchResult],
        cx: &Context<Self>,
    ) -> AnyElement {
        if !self.quick()
            && self.criteria.types == [SearchResultKind::Item]
            && let Some(page) = &self.page
            && !page.board_tables.is_empty()
        {
            return self
                .cross_boards(rows, &page.board_tables, cx)
                .into_any_element();
        }
        let files = !self.quick()
            && rows
                .iter()
                .all(|result| result.kind == SearchResultKind::File);
        div()
            .id("global-search-results")
            .role(Role::ListBox)
            .aria_label("Search results")
            .flex()
            .when(self.quick(), |list| {
                list.flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
            })
            .when(files, |list| list.flex_wrap().gap_3())
            .when(!files, |list| list.flex_col().gap_1())
            .children(rows.iter().enumerate().map(|(index, result)| {
                match (self.quick(), result.kind) {
                    (
                        false,
                        SearchResultKind::Update
                        | SearchResultKind::File
                        | SearchResultKind::Person,
                    ) => self.result_card(result, index, cx).into_any_element(),
                    _ => self.result_row(result, index, cx).into_any_element(),
                }
            }))
            .into_any_element()
    }

    fn result_row(
        &self,
        result: &GlobalSearchResult,
        index: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let quick = self.quick();
        let active = index == self.active_result;
        let context = result_context(result);
        let destination = result.clone();
        div()
            .id(SharedString::from(format!(
                "global-search-result-{}",
                result.key
            )))
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                if *hovered && view.active_result != index {
                    view.active_result = index;
                    cx.notify();
                }
            }))
            .child(
                Button::new(SharedString::from(format!(
                    "open-search-result-{}",
                    result.key
                )))
                .ghost()
                .w_full()
                .h_auto()
                .py_2()
                .justify_start()
                .tab_stop(!quick)
                .selected(active)
                .accessibility_label(result.title.clone())
                .child(
                    div()
                        .flex_none()
                        .size(px(35.))
                        .rounded_md()
                        .bg(cx.theme().accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(kind_icon(result.kind)).with_size(px(19.))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .w_full()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(highlight(&result.title, &self.criteria.query, cx)),
                                )
                                .children(result.archived.then(|| archived_badge(cx))),
                        )
                        .children((!context.is_empty()).then(|| {
                            div()
                                .max_w_full()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(context)
                        }))
                        .children((!quick && !result.snippet.is_empty()).then(|| {
                            div()
                                .max_w_full()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(highlight(&result.snippet, &self.criteria.query, cx))
                        }))
                        .children(
                            (!quick)
                                .then(|| {
                                    result.created_at.as_ref().map(|date| {
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(date_label(date, self.personal.date_format))
                                    })
                                })
                                .flatten(),
                        ),
                )
                .children((!quick).then(|| {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(kind_name(result.kind))
                }))
                .children((quick && active).then(|| keycap("Enter", cx)))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.activate(destination.clone(), window, cx)
                })),
            )
    }

    pub(crate) fn export_ticket(&self) -> Option<u64> {
        self.exporting.then_some(self.export_generation)
    }

    pub(crate) fn finish_export(&mut self, outcome: Result<bool, String>, cx: &mut Context<Self>) {
        self.exporting = false;
        match outcome {
            Err(message) => self.action_error = Some(message.into()),
            Ok(false) => self.export_status = Some("Export cancelled.".into()),
            Ok(true) => {
                self.export_status = self.page.as_ref().map(|page| {
                    format!("Exported all {} matching items.", page.total_count).into()
                });
            }
        }
        cx.notify();
    }

    fn cross_boards(
        &self,
        rows: &[&GlobalSearchResult],
        tables: &[SearchBoardTable],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let by_item: HashMap<_, _> = rows
            .iter()
            .enumerate()
            .filter_map(|(index, result)| result.item_id.map(|item| (item, (index, *result))))
            .collect();
        div()
            .id("cross-board-search-results")
            .role(Role::ListBox)
            .aria_label("Cross-board search results")
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().child("Items grouped by board and group"))
                    .child(
                        Button::new("search-export")
                            .small()
                            .icon(IconName::Download)
                            .label(if self.exporting {
                                "Preparing Excel…"
                            } else {
                                "Export to Excel"
                            })
                            .disabled(self.exporting || rows.is_empty())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.export_generation += 1;
                                view.exporting = true;
                                view.action_error = None;
                                view.export_status = None;
                                cx.emit(GlobalSearchEvent::Export(view.criteria.clone()));
                                cx.notify();
                            })),
                    )
                    .children(self.exporting.then(|| {
                        Button::new("search-cancel-export")
                            .small()
                            .ghost()
                            .label("Cancel export")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.exporting = false;
                                view.export_status = Some("Export cancelled.".into());
                                cx.notify();
                            }))
                    })),
            )
            .children(self.export_status.clone())
            .children(
                tables
                    .iter()
                    .map(|table| self.board_table(table, &by_item, cx)),
            )
    }

    fn board_table(
        &self,
        table: &SearchBoardTable,
        by_item: &HashMap<Uuid, (usize, &GlobalSearchResult)>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let first = table
            .items
            .iter()
            .find_map(|item| by_item.get(&item.id).map(|(_, row)| *row));
        let board = table.board_id;
        let archived = first.is_some_and(|result| result.archived);
        let workspace = first.and_then(|result| result.workspace_name.clone());
        let cells: HashMap<_, _> = table
            .cells
            .iter()
            .map(|cell| ((cell.item_id, cell.column_id), cell))
            .collect();
        let groups = table.groups.iter().filter_map(|group| {
            let items = table
                .items
                .iter()
                .filter_map(|item| by_item.get(&item.id))
                .filter(|(_, result)| result.group_id.as_deref() == Some(group.id.as_str()))
                .copied()
                .collect::<Vec<_>>();
            if items.is_empty() {
                return None;
            }
            let color = Hsla::parse_hex(&group.color).unwrap_or(cx.theme().primary);
            let column_width = |column: &BoardColumn| px(column.width.clamp(100, 320) as f32);
            let table_width = table
                .columns
                .iter()
                .fold(px(280.), |width, column| width + column_width(column));
            Some(
                div()
                    .id(SharedString::from(format!(
                        "search-group-{board}-{}",
                        group.id
                    )))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_l(px(5.))
                    .border_color(color)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1()
                            .child(
                                div()
                                    .text_color(color)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(group.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{} loaded items", items.len())),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "search-group-scroll-{board}-{}",
                                group.id
                            )))
                            .overflow_x_scroll()
                            .max_w_full()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w(table_width)
                                    .min_w_full()
                                    .child(
                                        div()
                                            .flex()
                                            .items_stretch()
                                            .child(table_cell(px(280.), "Item".to_owned(), cx))
                                            .children(table.columns.iter().map(|column| {
                                                table_cell(
                                                    column_width(column),
                                                    column.title.clone(),
                                                    cx,
                                                )
                                            })),
                                    )
                                    .children(items.into_iter().map(|(index, result)| {
                                        let id = result.item_id.unwrap_or_default();
                                        let destination = result.clone();
                                        let title = if result.is_subitem {
                                            format!("↳  {}", result.title)
                                        } else {
                                            result.title.clone()
                                        };
                                        div()
                                            .id(SharedString::from(format!(
                                                "search-item-row-{}",
                                                result.key
                                            )))
                                            .flex()
                                            .when(index == self.active_result, |row| {
                                                row.bg(cx.theme().selection)
                                            })
                                            .on_hover(cx.listener(move |view, hovered, _, cx| {
                                                if *hovered && view.active_result != index {
                                                    view.active_result = index;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .w(px(280.))
                                                    .flex_none()
                                                    .border_r_1()
                                                    .border_b_1()
                                                    .border_color(cx.theme().border)
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "open-cross-board-item-{id}"
                                                        )))
                                                        .ghost()
                                                        .w_full()
                                                        .small()
                                                        .justify_start()
                                                        .child(div().truncate().child(title))
                                                        .on_click(cx.listener(
                                                            move |view, _, window, cx| {
                                                                view.activate(
                                                                    destination.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                    ),
                                            )
                                            .children(table.columns.iter().map(|column| {
                                                let value = cells.get(&(id, column.id)).copied();
                                                self.table_value(
                                                    table,
                                                    column,
                                                    value,
                                                    column_width(column),
                                                    cx,
                                                )
                                            }))
                                    })),
                            ),
                    ),
            )
        });
        let destination = first
            .map(|row| to_board(row))
            .unwrap_or_else(|| GlobalSearchResult {
                board_id: Some(board),
                kind: SearchResultKind::Board,
                title: table.board_name.clone(),
                ..Default::default()
            });
        div()
            .id(SharedString::from(format!("search-board-{board}")))
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("open-search-board-{board}")))
                            .ghost()
                            .label(table.board_name.clone())
                            .font_weight(FontWeight::SEMIBOLD)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.activate(destination.clone(), window, cx)
                            })),
                    )
                    .children(archived.then(|| archived_badge(cx)))
                    .children(
                        workspace
                            .map(|name| div().text_color(cx.theme().muted_foreground).child(name)),
                    ),
            )
            .children(groups)
    }

    fn table_value(
        &self,
        table: &SearchBoardTable,
        column: &BoardColumn,
        cell: Option<&TypedCell>,
        width: Pixels,
        cx: &App,
    ) -> impl IntoElement {
        let value = cell.map(|cell| &cell.value);
        let choice = (column.kind == ColumnKind::Status)
            .then(|| {
                let key = match value {
                    Some(CellValue::Status(Some(key))) => key,
                    _ => "empty",
                };
                table
                    .labels
                    .iter()
                    .find(|labels| labels.column_id == column.id)
                    .and_then(|labels| labels.choices.iter().find(|choice| choice.key == key))
            })
            .flatten();
        let caption = if let Some(choice) = choice {
            choice.label.clone()
        } else {
            value.map_or_else(String::new, |value| {
                crate::item_value::display_cell(value, column, &self.personal, true, |id| {
                    table
                        .people
                        .iter()
                        .find(|person| person.id == id)
                        .map_or_else(|| id.to_owned(), |person| person.name.clone())
                })
            })
        };
        table_cell(width, caption, cx).when_some(
            choice.and_then(|choice| Hsla::parse_hex(&choice.color).ok()),
            |cell, color| cell.bg(color).text_color(gpui_kit::white()),
        )
    }

    fn result_card(
        &self,
        result: &GlobalSearchResult,
        index: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let id = result.key.clone();
        let person = result.kind == SearchResultKind::Person;
        let file = result.kind == SearchResultKind::File;
        let name = if person || file {
            result.title.clone()
        } else {
            result
                .author_name
                .as_deref()
                .unwrap_or("Unknown author")
                .to_owned()
        };
        let caption = if person {
            [
                result.person_role.as_deref(),
                result.person_source.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        } else if file {
            file_details(result)
        } else {
            result.created_at.as_ref().map_or_else(String::new, |date| {
                date_label(date, self.personal.date_format)
            })
        };
        let preview = result.clone();
        let preview_action = if person {
            "View profile".to_owned()
        } else if file {
            format!("Preview {}", result.title)
        } else {
            "Preview update".to_owned()
        };
        div()
            .id(SharedString::from(format!("search-card-{id}")))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .mb_2()
            .when(file || person, |card| card.w(px(265.)).max_w_full())
            .border_1()
            .rounded_md()
            .border_color(if index == self.active_result {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                if *hovered && view.active_result != index {
                    view.active_result = index;
                    cx.notify();
                }
            }))
            .children(file.then(|| {
                let preview = preview.clone();
                Button::new(SharedString::from(format!("search-file-preview-{id}")))
                    .ghost()
                    .w_full()
                    .h(px(120.))
                    .bg(cx.theme().muted)
                    .accessibility_label(preview_action.clone())
                    .child(Icon::new(IconName::File).with_size(px(42.)))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_preview(preview.clone(), window, cx)
                    }))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children((!file).then(|| avatar(&name, cx)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .children((!caption.is_empty()).then(|| {
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(caption)
                            })),
                    )
                    .children(result.post_is_reply.then(|| div().text_xs().child("Reply")))
                    .children(result.archived.then(|| archived_badge(cx)))
                    .children((!file).then(|| {
                        let preview = preview.clone();
                        Button::new(SharedString::from(format!("search-result-preview-{id}")))
                            .ghost()
                            .small()
                            .label(preview_action)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_preview(preview.clone(), window, cx)
                            }))
                    })),
            )
            .children((!person && !file).then(|| {
                let destination = result.clone();
                Button::new(SharedString::from(format!("search-update-context-{id}")))
                    .ghost()
                    .small()
                    .justify_start()
                    .label(
                        result
                            .item_name
                            .clone()
                            .unwrap_or_else(|| result.title.clone()),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(GlobalSearchEvent::Open(destination.clone()))
                    }))
            }))
            .children((!person).then(|| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(result_context(result))
            }))
            .children((!person && !file).then(|| {
                let preview = preview.clone();
                Button::new(SharedString::from(format!("search-update-snippet-{id}")))
                    .ghost()
                    .w_full()
                    .h_auto()
                    .justify_start()
                    .py_2()
                    .child(
                        div()
                            .whitespace_normal()
                            .child(if result.snippet.is_empty() {
                                "Preview this update".to_owned()
                            } else {
                                result.snippet.clone()
                            }),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_preview(preview.clone(), window, cx)
                    }))
            }))
            .children((!result.attachments.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(result.attachments.iter().map(|file| {
                        let destination = GlobalSearchResult {
                            kind: SearchResultKind::File,
                            title: file.name.clone(),
                            file_id: Some(file.id),
                            file_size: Some(file.size),
                            href: file.href.clone(),
                            content_type: Some(file.content_type.clone()),
                            attachments: vec![],
                            attachment_count: 0,
                            ..result.clone()
                        };
                        self.attachment_button(destination, file.available, cx)
                    }))
                    .children(result.has_more_attachments.then(|| {
                        let preview = preview.clone();
                        Button::new(SharedString::from(format!("search-view-all-{id}")))
                            .small()
                            .ghost()
                            .label(format!("View all {} attachments", result.attachment_count))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_preview(preview.clone(), window, cx)
                            }))
                    }))
            }))
            .children((!person).then(|| self.destinations(result, cx)))
    }

    fn destinations(&self, result: &GlobalSearchResult, cx: &Context<Self>) -> impl IntoElement {
        let links = if result.archived {
            vec![("Open archived item", result.clone())]
        } else {
            [
                (result.post_id.is_some(), "Go to update", result.clone()),
                (result.item_id.is_some(), "Go to item", to_item(result)),
                (result.board_id.is_some(), "Go to board", to_board(result)),
            ]
            .into_iter()
            .filter(|(visible, _, _)| *visible)
            .map(|(_, label, destination)| (label, destination))
            .collect()
        };
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children((result.attachment_count > 0).then(|| {
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} attachment{}",
                        result.attachment_count,
                        if result.attachment_count == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ))
            }))
            .children(
                (result.kind == SearchResultKind::File
                    && result.file_id.is_some()
                    && !result.archived)
                    .then(|| {
                        let file = result.clone();
                        Button::new(SharedString::from(format!(
                            "search-download-{}",
                            result.key
                        )))
                        .ghost()
                        .small()
                        .icon(IconName::Download)
                        .label("Download")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(GlobalSearchEvent::Open(file.clone()))
                        }))
                    }),
            )
            .children(links.into_iter().map(|(label, destination)| {
                let mut destination = destination;
                if label == "Go to update" {
                    destination.kind = SearchResultKind::Update;
                    destination.file_id = None;
                }
                Button::new(SharedString::from(format!(
                    "search-destination-{}-{label}",
                    result.key
                )))
                .ghost()
                .small()
                .label(label)
                .text_color(cx.theme().link)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(GlobalSearchEvent::Open(destination.clone()))
                }))
            }))
    }

    fn attachment_button(
        &self,
        destination: GlobalSearchResult,
        available: bool,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(format!(
            "search-attachment-{}-{}",
            destination.key,
            destination.file_id.unwrap_or_default()
        )))
        .small()
        .ghost()
        .disabled(!available && !destination.archived)
        .icon(IconName::File)
        .label(destination.title.clone())
        .on_click(cx.listener(move |view, _, window, cx| {
            view.open_preview(destination.clone(), window, cx)
        }))
    }

    pub(super) fn open_preview(
        &mut self,
        result: GlobalSearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if result.archived {
            cx.emit(GlobalSearchEvent::Open(result));
        } else {
            if self.preview.is_none() {
                self.preview_return = window.focused(cx);
            }
            self.preview_focus.focus(window, cx);
            // An attachment opens above its conversation. Back returns to the
            // thread, including the reply that originally matched the search.
            if result.kind == SearchResultKind::File
                && self
                    .preview
                    .as_ref()
                    .is_some_and(|row| row.kind == SearchResultKind::Update)
            {
                self.attachment_origin = self.preview.take();
            } else {
                self.linked_update = None;
            }
            self.related_link = result
                .person_id
                .as_ref()
                .filter(|_| result.kind == SearchResultKind::Person)
                .map(|id| {
                    let address = self.services.search_link(&related_items(id));
                    crate::item::ShareLink::related_items(self.session.clone(), address, window, cx)
                });
            if result.kind == SearchResultKind::Update {
                self.load_update_preview(&result, cx);
            } else if result.kind == SearchResultKind::File {
                self.load_file_preview(&result, cx);
            }
            self.preview = Some(result);
            cx.notify();
        }
    }

    fn load_update_preview(&mut self, result: &GlobalSearchResult, cx: &mut Context<Self>) {
        self.file_request = None;
        self.linked_update = None;
        let (Some(board), Some(item), Some(post)) =
            (result.board_id, result.item_id, result.post_id)
        else {
            self.linked_update = Some(Err("This update is unavailable.".into()));
            return;
        };
        let session = self.session.clone();
        let executor = cx.background_executor().clone();
        self.file_request = Some(cx.spawn(async move |view, cx| {
            let result =
                crate::session::read_linked_update(&session, board, item, post, &executor).await;
            _ = view.update(cx, |view, cx| {
                view.file_request = None;
                view.linked_update = match result {
                    Ok(update) => {
                        view.thread_scroll = ScrollHandle::new();
                        if let Some(index) = update.posts.iter().position(|p| p.id == update.target_post_id) {
                            view.thread_scroll.scroll_to_item(index);
                        }
                        Some(Ok(update))
                    }
                    Err(EditError::SessionRejected) => {
                        cx.emit(GlobalSearchEvent::SessionRejected);
                        None
                    }
                    Err(error) => Some(Err(crate::home::reason(&error).into())),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_file_preview(&mut self, result: &GlobalSearchResult, cx: &mut Context<Self>) {
        self.file_request = None;
        let Some((board, column, item, file)) = crate::workspace::search_file_target(result) else {
            self.file_preview = Some(FilePreview::Unavailable(
                "This file preview is unavailable.",
            ));
            return;
        };
        let content_type = result.content_type.clone().unwrap_or_default();
        let format = ImageFormat::from_mime_type(&content_type);
        let is_text = content_type.starts_with("text/")
            || [".txt", ".md", ".csv", ".json", ".log", ".rs"]
                .iter()
                .any(|extension| result.title.to_ascii_lowercase().ends_with(extension));
        if !is_text && format.is_none() {
            self.file_preview = Some(FilePreview::Unavailable(
                "Preview is unavailable for this file type.",
            ));
            return;
        }
        self.file_preview = Some(FilePreview::Loading);
        let session = self.session.clone();
        let executor = cx.background_executor().clone();
        self.file_request = Some(cx.spawn(async move |view, cx| {
            let result = match column {
                Some(column) => {
                    crate::session::read_file(&session, board, column, item, file, &executor).await
                }
                None => {
                    crate::session::read_item_file(&session, board, item, file, &executor).await
                }
            };
            _ = view.update(cx, |view, cx| {
                view.file_request = None;
                view.file_preview = match result {
                    Ok(bytes) => Some(if let Some(format) = format {
                        FilePreview::Image(Arc::new(Image::from_bytes(format, bytes)))
                    } else if bytes.len() > 1024 * 1024 {
                        FilePreview::Unavailable("Text preview is limited to 1 MiB.")
                    } else {
                        match String::from_utf8(bytes) {
                            Ok(text) => FilePreview::Text(text),
                            Err(_) => FilePreview::Unavailable("This file is not UTF-8 text."),
                        }
                    }),
                    Err(EditError::SessionRejected) => {
                        cx.emit(GlobalSearchEvent::SessionRejected);
                        None
                    }
                    Err(error) => Some(FilePreview::Failed(crate::home::reason(&error).into())),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn preview_panel(
        &self,
        result: &GlobalSearchResult,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let person = result.kind == SearchResultKind::Person;
        let file = result.kind == SearchResultKind::File;
        let related = result.person_id.clone().filter(|_| person);
        div()
            .id("search-preview-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(gpui_kit::black().opacity(0.55))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.dismiss(window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id("search-result-preview")
                    .role(Role::Dialog)
                    .aria_label(if person {
                        "Person profile"
                    } else if file {
                        "File preview"
                    } else {
                        "Preview update"
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(px(if person || file { 620. } else { 900. }))
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_lg()
                    .p_4()
                    .bg(cx.theme().popover)
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(person.then(|| avatar(&result.title, cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if person || file {
                                        result.title.clone()
                                    } else {
                                        "Preview update".to_owned()
                                    }),
                            )
                            .child(
                                Button::new("close-search-preview")
                                    .ghost()
                                    .icon(IconName::Close)
                                    .accessibility_label("Close preview")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.dismiss(window, cx);
                                    })),
                            ),
                    )
                    .children(person.then(|| {
                        div().flex().flex_col().gap_2().children(
                            [
                                ("Role", result.person_role.as_deref()),
                                ("Type", result.person_kind.as_deref()),
                                (
                                    "Record",
                                    result.person_source.as_deref().map(|source| {
                                        if source == "Imported" {
                                            "Imported Monday person"
                                        } else {
                                            "Boardcraft account"
                                        }
                                    }),
                                ),
                            ]
                            .into_iter()
                            .filter_map(|(label, value)| {
                                value.map(|value| {
                                    div()
                                        .flex()
                                        .gap_3()
                                        .child(
                                            div()
                                                .w(px(84.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(label),
                                        )
                                        .child(value.to_owned())
                                })
                            }),
                        )
                    }))
                    .children(file.then(|| {
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(file_details(result))
                    }))
                    .children(file.then(|| self.file_preview_content(cx)))
                    .children((!person && !file).then(|| {
                        let destination = result.clone();
                        div().flex().items_center().flex_wrap().gap_3().pb_3()
                            .border_b_1().border_color(cx.theme().border)
                            .child(div().font_weight(FontWeight::SEMIBOLD)
                                .child(result.item_name.clone().unwrap_or_else(|| result.title.clone())))
                            .child(div().flex_1().text_xs().text_color(cx.theme().muted_foreground)
                                .child(result_context(result)))
                            .child(Button::new("search-preview-go-update").ghost().small()
                                .text_color(cx.theme().link).label("Go to update")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(GlobalSearchEvent::Open(destination.clone()))
                                })))
                    }))
                    .children((!person && !file).then(|| self.update_preview_content(result, cx)))
                    .children(file.then(|| self.destinations(result, cx)))
                    .children(related.map(|id| {
                        Button::new("search-preview-related-items")
                            .primary()
                            .label("View related items")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.preview = None;
                                view.related_link = None;
                                view.apply(related_items(&id), window, cx);
                                view.focus_query(window, cx);
                            }))
                    }))
                    .children(self.related_link.clone())
                    .focus_trap("search-preview-focus", &self.preview_focus),
            )
    }

    fn update_preview_content(
        &self,
        result: &GlobalSearchResult,
        cx: &Context<Self>,
    ) -> AnyElement {
        match &self.linked_update {
            None => div()
                .flex()
                .gap_2()
                .child(Spinner::new())
                .child("Loading update and replies…")
                .into_any_element(),
            Some(Err(message)) => self
                .problem(
                    "retry-update-preview",
                    message.clone(),
                    cx.listener(|view, _, _, cx| {
                        if let Some(result) = view.preview.clone() {
                            view.load_update_preview(&result, cx);
                        }
                    }),
                    cx,
                )
                .into_any_element(),
            Some(Ok(update)) => div()
                .id("search-preview-thread")
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.thread_scroll)
                .flex()
                .flex_col()
                .gap_3()
                .children(update.posts.is_empty().then(|| "This update is unavailable. Open the item to review its current conversation."))
                .children(update.posts.iter().map(|post| {
                    let mut destination = result.clone();
                    destination.post_id = Some(post.id);
                    destination.parent_post_id = post.parent_id;
                    destination.post_is_reply = post.parent_id.is_some();
                    destination.href = format!(
                        "/boards/{}/items/{}/updates/{}",
                        update.board_id, update.item_id, post.id
                    );
                    let reactions: u64 = post.reactions.iter().map(|r| u64::from(r.count)).sum();
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().border)
                        .when(post.parent_id.is_some(), |row| row.ml_6())
                        .when(post.id == update.target_post_id, |row| {
                            row.border_l(px(3.)).border_color(cx.theme().primary)
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap_2()
                                .child(avatar(&post.author_name, cx))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(post.author_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(date_label(
                                            &post.created_at,
                                            self.personal.date_format,
                                        )),
                                )
                                .children(post.parent_id.map(|_| {
                                    div()
                                        .rounded_sm()
                                        .px_2()
                                        .text_xs()
                                        .bg(cx.theme().muted)
                                        .child("Reply")
                                }))
                                .children(post.edited.then(|| {
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Edited")
                                })),
                        )
                        .child(crate::item::updates::search_post_body(post, self.touch, cx))
                        .children(post.files.iter().filter_map(|file| {
                            let (board, item) = (result.board_id?, result.item_id?);
                            let destination = GlobalSearchResult {
                                key: format!("{}-{}", post.id, file.id),
                                kind: SearchResultKind::File,
                                title: file.name.clone(),
                                post_id: Some(post.id),
                                file_id: Some(file.id),
                                file_size: i64::try_from(file.size).ok(),
                                content_type: Some(file.content_type.clone()),
                                href: format!("/navigation/item-files/{board}/{item}/{}", file.id),
                                attachments: vec![],
                                attachment_count: 0,
                                ..result.clone()
                            };
                            Some(self.attachment_button(destination, true, cx))
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .children((reactions > 0).then(|| {
                                    div()
                                        .flex_1()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{reactions} reaction{}",
                                            if reactions == 1 { "" } else { "s" }
                                        ))
                                }))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "search-open-post-{}",
                                        post.id
                                    )))
                                    .ghost()
                                    .small()
                                    .label(if post.parent_id.is_some() {
                                        "Open reply"
                                    } else {
                                        "Open update"
                                    })
                                    .text_color(cx.theme().link)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(GlobalSearchEvent::Open(destination.clone()))
                                    })),
                                ),
                        )
                }))
                .into_any_element(),
        }
    }

    fn file_preview_content(&self, cx: &Context<Self>) -> AnyElement {
        match &self.file_preview {
            Some(FilePreview::Loading) => div()
                .p_3()
                .flex()
                .items_center()
                .gap_2()
                .child(Spinner::new())
                .child("Loading file…")
                .into_any_element(),
            Some(FilePreview::Image(image)) => img(image.clone())
                .w_full()
                .h(px(320.))
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            Some(FilePreview::Text(text)) => div()
                .whitespace_normal()
                .child(text.clone())
                .into_any_element(),
            Some(FilePreview::Unavailable(message)) => div()
                .text_color(cx.theme().muted_foreground)
                .child(*message)
                .into_any_element(),
            Some(FilePreview::Failed(message)) => self
                .problem(
                    "retry-file-preview",
                    message.clone(),
                    cx.listener(|view, _, _, cx| {
                        if let Some(result) = view.preview.clone() {
                            view.load_file_preview(&result, cx);
                        }
                    }),
                    cx,
                )
                .into_any_element(),
            None => div().into_any_element(),
        }
    }
}

fn table_cell(width: Pixels, caption: String, cx: &App) -> gpui_kit::Div {
    div()
        .w(width)
        .flex_none()
        .min_h(px(29.))
        .border_r_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .py_1()
        .px_2()
        .text_sm()
        .truncate()
        .child(caption)
}

fn related_items(id: &str) -> GlobalSearchInput {
    GlobalSearchInput {
        types: vec![SearchResultKind::Item],
        person_ids: vec![id.to_owned()],
        ..Default::default()
    }
}

fn result_context(result: &GlobalSearchResult) -> String {
    [
        result.workspace_name.as_deref(),
        result.board_name.as_deref(),
        result.group_name.as_deref(),
        result.is_subitem.then_some("Subitem"),
    ]
    .into_iter()
    .flatten()
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>()
    .join(" › ")
}

fn match_parts<'a>(text: &'a str, query: &str) -> Option<(&'a str, &'a str, &'a str)> {
    match_query(text, query.trim())
}

pub(super) fn match_query<'a>(text: &'a str, query: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let query = query.to_lowercase();
    if query.is_empty() {
        return None;
    }
    let index = text.to_lowercase().find(&query)?;
    // Lowercasing can change byte lengths, even before the matched range.
    let mut offset = 0;
    let mut start = None;
    for (position, ch) in text.char_indices() {
        if offset == index {
            start = Some(position);
        }
        offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if offset == index + query.len() {
            let end = position + ch.len_utf8();
            return Some((&text[..start?], &text[start?..end], &text[end..]));
        }
    }
    None
}

fn highlight(text: &str, query: &str, cx: &App) -> AnyElement {
    if let Some((before, matched, after)) = match_parts(text, query) {
        div()
            .flex()
            .min_w_0()
            .truncate()
            .child(div().truncate().child(before.to_owned()))
            .child(
                div()
                    .flex_none()
                    .bg(cx.theme().selection)
                    .child(matched.to_owned()),
            )
            .child(div().truncate().child(after.to_owned()))
            .into_any_element()
    } else {
        div().truncate().child(text.to_owned()).into_any_element()
    }
}

#[test]
fn search_highlights_original_text_after_case_conversion() {
    assert_eq!(match_query("K project", "k "), Some(("", "K ", "project")));
    assert_eq!(
        match_parts("İstanbul Kelvin!", " kelvin "),
        Some(("İstanbul ", "Kelvin", "!"))
    );
    assert_eq!(match_parts("ABab", "ab"), Some(("", "AB", "ab")));
    assert_eq!(match_parts("ABab", "  "), None);
}

fn to_item(result: &GlobalSearchResult) -> GlobalSearchResult {
    GlobalSearchResult {
        kind: SearchResultKind::Item,
        file_id: None,
        post_id: None,
        title: result
            .item_name
            .clone()
            .unwrap_or_else(|| result.title.clone()),
        ..result.clone()
    }
}

fn to_board(result: &GlobalSearchResult) -> GlobalSearchResult {
    GlobalSearchResult {
        kind: SearchResultKind::Board,
        file_id: None,
        post_id: None,
        item_id: None,
        title: result
            .board_name
            .clone()
            .unwrap_or_else(|| result.title.clone()),
        ..result.clone()
    }
}

fn avatar(name: &str, cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(34.))
        .rounded_full()
        .bg(cx.theme().selection)
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::SEMIBOLD)
        .child(initials(name))
}

fn archived_badge(cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .px_1()
        .rounded_sm()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground)
        .child("Archived")
}

fn date_label(value: &str, format: boardcraft_mobile_edit_client::UserDateFormat) -> String {
    crate::groups::date_caption(value.get(..10).unwrap_or(value), true, format)
}

fn file_details(result: &GlobalSearchResult) -> String {
    let size = result.file_size.map(|size| {
        if size < 1024 {
            format!("{size} B")
        } else if size < 1024 * 1024 {
            format!("{:.1} KB", size as f64 / 1024.)
        } else {
            format!("{:.1} MB", size as f64 / (1024. * 1024.))
        }
    });
    [result.content_type.as_deref(), size.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}
