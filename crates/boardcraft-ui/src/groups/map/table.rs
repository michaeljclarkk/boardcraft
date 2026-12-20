//! Table rows keep their existing cache; their settings use this screen's draft owner.
use super::*;
use boardcraft_client::{MainTableGroup, TableViewQuery, ViewPresentation};

#[cfg(all(test, not(target_family = "wasm")))]
mod tests;

impl ViewScreen {
    fn preview_table_sort(
        &mut self,
        settings: ViewSettings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.view.settings.as_ref() == Some(&settings) {
            self.discard_draft(w, cx);
            return;
        }
        let header_only = self.draft.is_none() || self.table_header_sort;
        let revision = self
            .draft
            .as_ref()
            .map_or(self.view.revision, |draft| draft.revision);
        self.draft = Some(MapDraft { revision, settings });
        self.table_header_sort = header_only;
        self.persist_draft(w, cx);
        self.read(Duration::ZERO, w, cx);
    }
    pub(in crate::groups) fn set_table_bounds(
        &mut self,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.is_table() && self.content_bounds != Some(bounds) {
            self.content_bounds = Some(bounds);
            self.available_height = Some(bounds.size.height);
            cx.notify();
        }
    }
    fn save_table_settings(
        &mut self,
        settings: ViewSettings,
        section: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_save.is_some() {
            return;
        }
        let revision = self
            .draft
            .as_ref()
            .map_or(self.view.revision, |draft| draft.revision);
        let mut settings = settings;
        settings.search = self.view.settings.as_ref().unwrap().search.clone();
        let input = boardcraft_client::SaveVisualView::new(
            self.view.id,
            self.view.name.clone(),
            revision,
            ViewKind::Table,
            settings.clone(),
        );
        self.draft = Some(MapDraft { revision, settings });
        self.persist_draft(w, cx);
        let (binding, board) = (self.binding.clone(), self.board);
        self.table_save = Some(cx.spawn_in(w, async move |screen, cx| {
            let result = session::save_visual_view(&binding, board, &input, cx.background_executor()).await;
            let _ = screen.update_in(cx, |screen, w, cx| {
                screen.table_save = None;
                match result {
                    Ok(saved) => screen.accept_saved(saved, w, cx),
                    Err(error) => {
                        screen.error = Some(match error {
                            EditError::Conflict => "This view changed. Your settings are kept. Reload saved settings before retrying.",
                            EditError::ViewValidation(reason) => reason.message(),
                            _ => "Could not save view settings. Your settings are kept. Try again.",
                        }.into());
                        screen.open_section(section, w, cx);
                        if let Some(settings) = &screen.settings { let error = screen.error.clone(); settings.update(cx, |settings, cx| { settings.error = error; settings.reload_saved(w, cx); }); }
                    }
                }
                cx.notify();
            });
        }));
    }
    pub(super) fn read_table(&mut self, delay: Duration, w: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        self.request = Some(cx.spawn_in(w, async move |_, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let _ = owner.update_in(cx, |table, w, cx| table.project_table_view(w, cx));
        }));
    }
    pub(in crate::groups) fn table_query(&self) -> TableViewQuery {
        if self.draft.is_none() && self.table_search.is_none() {
            return TableViewQuery::saved(Some(self.view.id));
        }
        let mut settings = self.settings_snapshot();
        if let Some(search) = &self.table_search {
            settings.search = search.clone();
        }
        TableViewQuery::preview(Some(self.view.id), settings)
    }
}

impl Table {
    pub(in crate::groups) fn table_name_width(&self) -> Option<f32> {
        if let Some(resize) = &self.columns.resize
            && resize.column.is_nil()
        {
            return Some(resize.width as f32 / 16.);
        }
        self.accepted_table_query
            .as_ref()
            .and_then(|query| query.settings.as_ref())
            .or_else(|| {
                self.read
                    .saved_view()
                    .and_then(|saved| saved.settings.as_ref())
            })
            .and_then(|settings| {
                settings
                    .column_widths
                    .iter()
                    .find(|width| width.column_id == "$name")
            })
            .map(|width| width.width as f32 / 16.)
    }
    pub(in crate::groups) fn table_draft_notice(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let screen = self
            .map_view
            .as_ref()
            .filter(|screen| screen.read(cx).is_table() && screen.read(cx).draft.is_some())?
            .clone();
        let reset = screen.downgrade();
        let review = screen.downgrade();
        Some(
            div()
                .id("table-view-draft")
                .role(Role::Status)
                .test_support()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_sm()
                .child("Unsaved view settings")
                .child(
                    Button::new("table-view-review")
                        .label("Review & save")
                        .ghost()
                        .on_click(move |_, w, cx| {
                            let _ = review.update(cx, |screen, cx| {
                                screen.open_section(Section::Filters, w, cx)
                            });
                        }),
                )
                .child(
                    Button::new("table-view-reset")
                        .label("Reset")
                        .ghost()
                        .on_click(move |_, w, cx| {
                            let _ = reset.update(cx, |screen, cx| screen.discard_draft(w, cx));
                        }),
                )
                .into_any_element(),
        )
    }
    pub(in crate::groups) fn table_settings_open(&self, cx: &App) -> bool {
        self.map_view
            .as_ref()
            .is_some_and(|screen| screen.read(cx).is_table() && screen.read(cx).settings.is_some())
    }
    pub(in crate::groups) fn table_sortable_column(kind: ColumnKind) -> bool {
        settings::sortable(kind)
    }
    pub(in crate::groups) fn sort_table_column(
        &mut self,
        column: &str,
        subsort: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut next) = self.table_settings(cx) else {
            return;
        };
        let rule = next
            .sorts
            .iter()
            .find(|sort| sort.column_id == column)
            .cloned();
        let mut sort = rule
            .clone()
            .unwrap_or_else(|| boardcraft_client::ViewSort::new(column));
        sort.direction = if rule
            .is_some_and(|rule| rule.direction == boardcraft_client::ViewSortDirection::Asc)
        {
            boardcraft_client::ViewSortDirection::Desc
        } else {
            boardcraft_client::ViewSortDirection::Asc
        };
        if subsort {
            if let Some(index) = next
                .sorts
                .iter()
                .position(|entry| entry.column_id == column)
            {
                next.sorts[index] = sort;
            } else if next.sorts.len() < 10 {
                next.sorts.push(sort);
            }
        } else {
            next.sorts = vec![sort];
        }
        self.change_table_settings(next, Section::Sort, false, w, cx);
    }

    pub(in crate::groups) fn clear_table_column_sort(
        &mut self,
        column: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut next) = self.table_settings(cx) {
            next.sorts.retain(|sort| sort.column_id != column);
            self.change_table_settings(next, Section::Sort, false, w, cx);
        }
    }

    pub(in crate::groups) fn change_table_settings(
        &mut self,
        settings: ViewSettings,
        section: Section,
        save: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(screen) = self
            .map_view
            .clone()
            .filter(|screen| screen.read(cx).is_table())
        else {
            return;
        };
        if save && screen.read(cx).table_save.is_some() {
            return;
        }
        if !self.read.is_editable() && save {
            return;
        }
        w.defer(cx, move |w, cx| {
            screen.update(cx, |screen, cx| {
                if save {
                    screen.save_table_settings(settings, section, w, cx);
                } else {
                    screen.preview_table_sort(settings, w, cx);
                }
            })
        });
    }

    pub(in crate::groups) fn table_settings_overlay(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.map_view
            .as_ref()
            .filter(|screen| screen.read(cx).is_table() && self.presentation.is_touch())
            .and_then(|screen| screen.update(cx, |screen, cx| screen.native_settings(cx)))
    }

    pub(in crate::groups) fn table_sort_controls(
        &self,
        group: &str,
        column: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let settings = self.table_settings(cx)?;
        let rule = settings
            .sorts
            .iter()
            .position(|sort| sort.column_id == column);
        let ascending = rule.is_some_and(|index| {
            settings.sorts[index].direction == boardcraft_client::ViewSortDirection::Asc
        });
        let key = column.to_owned();
        let title = title.to_owned();
        let sorted = rule.is_some();
        let toggle_key = key.clone();
        let clear_key = key.clone();
        Some(
            div()
                .flex()
                .items_center()
                .flex_none()
                .gap_0()
                .when(sorted, |row| {
                    row.child(
                        Button::new(format!("table-sort-save-{group}-{key}"))
                            .icon(IconName::Check)
                            .accessibility_label("Save sort to this view")
                            .ghost()
                            .xsmall()
                            .disabled(!self.read.is_editable())
                            .on_click(cx.listener(|table, _, w, cx| {
                                if let Some(settings) = table.table_settings(cx) {
                                    table.change_table_settings(
                                        settings,
                                        Section::Sort,
                                        true,
                                        w,
                                        cx,
                                    );
                                }
                            })),
                    )
                })
                .child(
                    Button::new(format!("table-sort-{group}-{key}"))
                        .icon(if sorted {
                            if ascending {
                                IconName::ArrowUp
                            } else {
                                IconName::ArrowDown
                            }
                        } else {
                            IconName::ChevronsUpDown
                        })
                        .accessibility_label(format!("Sort by {title}"))
                        .ghost()
                        .xsmall()
                        .on_click(cx.listener(
                            move |table, event: &gpui_kit::ClickEvent, w, cx| {
                                table.sort_table_column(
                                    &toggle_key,
                                    event.modifiers().control || event.modifiers().platform,
                                    w,
                                    cx,
                                );
                            },
                        )),
                )
                .when(sorted, |row| {
                    row.child(
                        Button::new(format!("table-sort-clear-{group}-{key}"))
                            .icon(IconName::Close)
                            .accessibility_label(format!("Clear sort on {title}"))
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(move |table, _, w, cx| {
                                table.clear_table_column_sort(&clear_key, w, cx);
                            })),
                    )
                })
                .into_any_element(),
        )
    }
    pub(in crate::groups) fn canonical_table_settings_trigger(
        &self,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.map_view
            .as_ref()
            .filter(|screen| screen.read(cx).is_table())
            .map(|screen| {
                screen.update(cx, |screen, cx| {
                    screen.settings_trigger_blocked(blocked, cx)
                })
            })
    }

    pub(in crate::groups) fn mount_table_settings(
        &mut self,
        saved: &SavedView,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if saved.kind != ViewKind::Table || saved.settings.is_none() {
            self.map_view = None;
            self.columns.presented = None;
            self.presented_groups = None;
            self.accepted_table_query = self
                .read
                .saved_view()
                .map(|saved| TableViewQuery::saved(Some(saved.id)));
            return;
        }
        let columns = self
            .columns
            .accepted
            .as_ref()
            .map_or_else(Vec::new, |c| c.columns.clone());
        let matched_items = self
            .read
            .view_groups()
            .iter()
            .map(|group| group.total_count)
            .sum();
        if self
            .accepted_table_query
            .as_ref()
            .is_none_or(|query| query.view_id != Some(saved.id))
        {
            self.accepted_table_query = Some(TableViewQuery::saved(Some(saved.id)));
        }
        if let Some(screen) = &self.map_view
            && screen.read(cx).is_table()
            && screen.read(cx).view_id() == saved.id
        {
            screen.update(cx, |screen, cx| {
                screen.columns = columns;
                screen.loading = false;
                screen.table_matched_items = matched_items;
                screen.accept_saved_definition(
                    saved.board_id,
                    saved.id,
                    saved.revision,
                    saved,
                    0,
                    w,
                    cx,
                );
                if let Some(settings) = &screen.settings {
                    settings.update(cx, |_, cx| cx.notify());
                }
                cx.notify();
            });
            let settings = screen.read(cx).settings_snapshot();
            self.sync_table_groups(&settings);
            self.sync_table_presentation(&settings);
            return;
        }
        let owner = cx.weak_entity();
        let binding = self.binding.clone();
        let board = self.board;
        let presentation = self.presentation;
        let actor = self
            .columns
            .accepted
            .as_ref()
            .map(|columns| columns.actor_id);
        let screen = cx.new(|cx| {
            ViewScreen::new(
                owner,
                binding,
                board,
                saved.clone(),
                columns,
                actor,
                presentation,
                cx,
            )
        });
        cx.observe(&screen, |_, _, cx| cx.notify()).detach();
        screen.update(cx, |screen, cx| screen.restore_draft(w, cx));
        screen.update(cx, |screen, _| {
            screen.loading = false;
            screen.table_matched_items = matched_items;
        });
        self.map_view = Some(screen);
        self.sync_table_groups(saved.settings.as_ref().unwrap());
        self.sync_table_presentation(saved.settings.as_ref().unwrap());
    }

    pub(in crate::groups) fn table_view_query(&self, cx: &App) -> Option<TableViewQuery> {
        if let Some(screen) = &self.map_view
            && screen.read(cx).is_table()
        {
            return Some(screen.read(cx).table_query());
        }
        self.read
            .saved_view()
            .map(|saved| TableViewQuery::saved(Some(saved.id)))
    }

    pub(in crate::groups) fn table_settings(&self, cx: &App) -> Option<ViewSettings> {
        self.map_view
            .as_ref()
            .filter(|screen| screen.read(cx).is_table())
            .map(|screen| screen.read(cx).settings_snapshot())
    }

    pub(in crate::groups) fn table_is_flat(&self, cx: &App) -> bool {
        self.table_settings(cx)
            .is_some_and(|s| s.presentation == ViewPresentation::Flat)
    }
    pub(in crate::groups) fn table_is_derived(&self, cx: &App) -> bool {
        self.table_settings(cx).is_some_and(|s| {
            s.presentation != ViewPresentation::Flat && s.group_by_column_id.is_some()
        })
    }
    pub(in crate::groups) fn table_manual_order(&self, cx: &App) -> bool {
        self.table_settings(cx).is_none_or(|s| {
            s.presentation != ViewPresentation::Flat
                && s.group_by_column_id.is_none()
                && s.sorts.is_empty()
        })
    }

    pub(in crate::groups) fn presented_groups(&self) -> &[MainTableGroup] {
        self.presented_groups
            .as_deref()
            .unwrap_or_else(|| self.read.groups())
    }

    fn sync_table_groups(&mut self, settings: &ViewSettings) {
        if settings.presentation == ViewPresentation::Flat {
            let roots = self
                .read
                .view_groups()
                .iter()
                .map(|group| group.total_count)
                .sum::<usize>();
            let children = self
                .read
                .view_groups()
                .iter()
                .map(|group| group.subitem_count)
                .sum::<usize>();
            self.presented_groups = Some(vec![serde_json::from_value(serde_json::json!({
                "id":"$all","name":"All items","colour":"#808080","revision":1,
                "collapsed":false,"item_count":roots+children,"subitem_count":children,"items":[]
            })).expect("flat display group")]);
            return;
        }
        self.presented_groups = Some(
            self.read
                .view_groups()
                .iter()
                .filter(|group| {
                    settings.group_by_column_id.is_some()
                        || settings.group_ids.is_empty()
                        || settings
                            .group_ids
                            .contains(group.source_group_id.as_ref().unwrap_or(&group.id))
                })
                .map(|group| {
                    serde_json::from_value(serde_json::json!({
                        "id":group.id,"name":group.name,"colour":group.color,"revision":1,
                        "collapsed":settings.collapsed_group_ids.contains(&group.id),
                        "item_count":group.total_count+group.subitem_count,
                        "subitem_count":group.subitem_count,"items":[]
                    }))
                    .expect("authorized display group")
                })
                .collect(),
        );
    }

    pub(in crate::groups) fn table_entry_group(&self, display: &str) -> Option<String> {
        let settings = self
            .accepted_table_query
            .as_ref()
            .and_then(|query| query.settings.as_ref())
            .or_else(|| {
                self.read
                    .saved_view()
                    .and_then(|saved| saved.settings.as_ref())
            });
        if let Some(settings) = settings {
            if settings.presentation == ViewPresentation::Flat {
                return self
                    .read
                    .groups()
                    .iter()
                    .find(|group| {
                        settings.group_ids.is_empty()
                            || settings.group_ids.iter().any(|id| id == group.id())
                    })
                    .or_else(|| self.read.groups().first())
                    .map(|group| group.id().to_owned());
            }
            if settings.group_by_column_id.is_some() {
                return None;
            }
        }
        Some(display.to_owned())
    }

    pub(in crate::groups) fn sync_table_presentation(&mut self, settings: &ViewSettings) {
        self.columns.presented = self.columns.accepted.as_ref().map(|schema| {
            let mut columns = schema.columns.clone();
            columns.sort_by_key(|column| {
                (
                    settings
                        .column_order
                        .iter()
                        .position(|id| id == &column.id.to_string())
                        .unwrap_or(usize::MAX),
                    column.position,
                    column.id,
                )
            });
            columns.retain(|column| !settings.hidden_column_ids.contains(&column.id.to_string()));
            for column in &mut columns {
                if let Some(width) = settings
                    .column_widths
                    .iter()
                    .find(|width| width.column_id == column.id.to_string())
                {
                    column.width = i64::from(width.width);
                }
            }
            columns
        });
    }

    pub(in crate::groups) fn refresh_projection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search_task.is_some() {
            self.projection_dirty = true;
            return;
        }
        self.read_projection(true, w, cx);
    }

    pub(in crate::groups) fn project_table_view(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.read_projection(false, w, cx);
    }

    fn read_projection(&mut self, background: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.table_view_query(cx) else {
            return;
        };
        self.projection_dirty = false;
        if let Some(settings) = &query.settings {
            self.sync_table_presentation(settings);
        }
        self.search_failed = false;
        let (binding, board) = (self.binding.clone(), self.board);
        let mut pages = vec![0];
        if self.accepted_table_query.as_ref() == Some(&query) {
            pages.extend(
                self.row_windows
                    .visible_pages()
                    .iter()
                    .copied()
                    .filter(|&page| page != 0),
            );
            if background {
                self.row_windows.include_loaded_pages(&mut pages);
            }
        }
        self.search_task = Some(cx.spawn_in(w, async move |table, cx| {
            let result =
                super::super::row_windows::table_view_snapshot(&binding, board, &query, pages)
                    .await;
            let _ = table.update_in(cx, |table, w, cx| {
                table.search_task = None;
                if table.table_view_query(cx).as_ref() != Some(&query) {
                    return;
                }
                let again = std::mem::take(&mut table.projection_dirty);
                match result {
                    Ok((read, columns, mut windows)) => {
                        if background
                            && table.accepted_table_query.as_ref() == Some(&query)
                            && table.merge_projected_pages(&read, &columns, &mut windows, w, cx)
                        {
                            table.search_failed = false;
                        } else {
                            let mut windows = windows.into_iter();
                            table.search_failed = !table.accept_table_view(
                                read,
                                columns,
                                windows.next(),
                                &query,
                                w,
                                cx,
                            );
                            if !table.search_failed {
                                for window in windows {
                                    if table.window_matches(&window, window.items.len()) {
                                        table.accept_row_window(window, w, cx);
                                    }
                                }
                            }
                        }
                    }
                    Err(
                        error @ (EditError::PermissionDenied
                        | EditError::SessionRejected
                        | EditError::Missing),
                    ) => return cx.emit(AccessLost(error)),
                    Err(_) => table.search_failed = !again,
                }
                if again {
                    table.refresh_projection(w, cx);
                }
                cx.notify();
            });
        }));
        if !background {
            cx.notify();
        }
    }

    pub(in crate::groups) fn accept_table_view(
        &mut self,
        read: MainTableRead,
        columns: boardcraft_client::ColumnTable,
        first: Option<boardcraft_client::TableWindow>,
        query: &TableViewQuery,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(saved) = read.saved_view().cloned() else {
            return false;
        };
        if saved.board_id != self.board
            || saved.kind != ViewKind::Table
            || saved.revision != read.view_revision()
            || columns.board_revision != read.revision()
            || query.view_id.is_some_and(|id| id != saved.id)
            || self
                .map_view
                .as_ref()
                .is_some_and(|screen| screen.read(cx).view.revision > saved.revision)
            || read.search_revision().is_none()
            || read.revision() < self.read.revision()
        {
            return false;
        }
        if let Some(screen) = &self.map_view {
            let refresh_search = {
                let screen = screen.read(cx);
                screen.draft.is_none()
                    && screen.table_search.is_some()
                    && screen.view.settings != saved.settings
            };
            if refresh_search {
                screen.update(cx, |screen, cx| {
                    screen.accept_saved_definition(
                        saved.board_id,
                        saved.id,
                        saved.revision,
                        &saved,
                        0,
                        w,
                        cx,
                    );
                    screen.read_table(Duration::ZERO, w, cx);
                });
                return true;
            }
        }
        let effective = query.settings.as_ref().or(saved.settings.as_ref()).cloned();
        let selection = std::mem::take(&mut self.selection);
        let records = std::mem::take(&mut self.selection_records);
        let anchor = self.anchor.take();
        self.result_search = effective
            .as_ref()
            .map_or_else(String::new, |s| s.search.clone());
        self.read = read;
        self.accepted_table_query = Some(query.clone());
        self.view_name = Some(saved.name.clone());
        self.columns.accepted = Some(columns.clone());
        self.mount_table_settings(&saved, w, cx);
        self.mount_snapshot(Some((columns, None)), first, w, cx);
        if let Some(settings) = effective {
            self.sync_table_presentation(&settings);
        }
        self.selection = selection;
        self.selection_records = records;
        self.anchor = anchor;
        self.reconcile = false;
        self.message = "";
        true
    }
}
