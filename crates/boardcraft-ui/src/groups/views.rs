//! Quick-filter drafts preview into this board visit; saved presets remain host-owned.
use super::*;
use boardcraft_mobile_edit_client::{ColumnKind, SavedView, StatusChoice, TableWindow};
use gpui_kit::{
    AnyElement, Hsla,
    base::{Selectable, StyledExt},
    component::{Colorize, Placement, button::ButtonVariants, popover::Popover},
};

pub(super) struct FilterDialog {
    owner: WeakEntity<Table>,
    baseline: ViewFilters,
    draft: ViewFilters,
    writable: bool,
    sheet: bool,
    groups: Vec<(String, String)>,
    legacy_statuses: Option<Vec<(String, Option<String>)>>,
    status_title: String,
    status_scope: Option<(session::Session, Uuid, Uuid)>,
    status_choices: Option<Vec<StatusChoice>>,
    status_request: Option<Task<()>>,
    closed: bool,
    preview: Option<Task<()>>,
}

impl FilterDialog {
    fn control_size(&self) -> gpui_kit::component::Size {
        if self.sheet {
            gpui_kit::component::Size::Large
        } else {
            gpui_kit::component::Size::Medium
        }
    }
    fn publish(&self, filters: ViewFilters, w: &mut Window, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        let _ = self.owner.update(cx, |table, cx| {
            if table
                .filter_dialog
                .as_ref()
                .is_some_and(|d| d.entity_id() == id)
            {
                table.apply_view_filters(filters, w, cx);
            }
        });
    }

    fn changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.preview = Some(cx.spawn_in(w, async move |dialog, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                dialog.preview = None;
                if !dialog.closed {
                    dialog.publish(dialog.draft.clone(), w, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_status(&mut self, value: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.closed {
            return;
        }
        match value {
            None => {
                self.draft.include_empty_status = !self.draft.include_empty_status;
                self.draft.status_values.clear();
            }
            Some(value) => {
                self.draft.include_empty_status = false;
                if self.draft.status_values.contains(&value) {
                    self.draft.status_values.retain(|key| key != &value);
                } else {
                    self.draft.status_values.push(value);
                }
            }
        }
        self.changed(w, cx);
    }

    fn toggle_group(&mut self, value: String, w: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.closed {
            return;
        }
        if self.draft.group_ids.is_empty() {
            self.draft.group_ids = self
                .groups
                .iter()
                .map(|g| g.0.clone())
                .filter(|id| id != &value)
                .collect();
        } else if self.draft.group_ids.contains(&value) {
            if self.draft.group_ids.len() == 1 {
                return;
            }
            self.draft.group_ids.retain(|id| id != &value);
        } else {
            self.draft.group_ids.push(value);
        }
        self.changed(w, cx);
    }

    fn finish(&mut self, discard: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let unpublished = self.preview.take().is_some();
        self.status_request = None;
        if discard || unpublished {
            self.publish(
                if discard {
                    self.baseline.clone()
                } else {
                    self.draft.clone()
                },
                w,
                cx,
            );
        }
        self.closed = true;
        let id = cx.entity_id();
        let _ = self.owner.update(cx, |table, cx| {
            if table
                .filter_dialog
                .as_ref()
                .is_some_and(|d| d.entity_id() == id)
            {
                table.filter_dialog = None;
                table.configure_text_cells(cx);
                cx.notify();
            }
        });
    }

    fn close(&mut self, discard: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.finish(discard, w, cx);
        if self.sheet {
            w.close_sheet(cx);
        } else if let Some(owner) = self.owner.upgrade() {
            let focus = owner.read(cx).filter_focus.clone();
            focus.focus(w, cx);
        }
    }

    fn read_status_choices(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((binding, board, column)) = self.status_scope.clone() else {
            return;
        };
        if self.closed || self.status_choices.is_some() || self.status_request.is_some() {
            return;
        }
        let executor = cx.background_executor().clone();
        self.status_request = Some(cx.spawn_in(w, async move |dialog, cx| {
            let result = session::read_status_labels(&binding, board, column, &executor).await;
            let _ = dialog.update_in(cx, |dialog, _, cx| {
                dialog.status_request = None;
                if let Ok(labels) = result
                    && labels.column_id == column
                {
                    dialog.status_choices = Some(labels.choices);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn count(&self, status: Option<&str>) -> Option<usize> {
        self.legacy_statuses.as_ref().map(|statuses| {
            statuses
                .iter()
                .filter(|(group, value)| {
                    (self.draft.group_ids.is_empty() || self.draft.group_ids.contains(group))
                        && value.as_deref() == status
                })
                .count()
        })
    }

    fn status_choice(
        &self,
        id: gpui_kit::ElementId,
        label: &str,
        value: Option<&str>,
        color: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> Button {
        let count = self.count(value);
        let selected = value.map_or(self.draft.include_empty_status, |value| {
            self.draft.status_values.iter().any(|key| key == value)
        });
        let value = value.map(str::to_owned);
        Button::new(id)
            .with_size(self.control_size())
            .accessibility_label(
                count.map_or_else(|| label.to_owned(), |count| format!("{label} ({count})")),
            )
            .w_full()
            .min_h_8()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .w_full()
                    .when_some(color, |row, color| {
                        row.child(div().size_2p5().rounded_full().bg(color))
                    })
                    .child(div().flex_1().child(label.to_owned()))
                    .when_some(count.filter(|&count| count != 0), |row, count| {
                        row.child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(count.to_string()),
                        )
                    }),
            )
            .selected(selected)
            .toggled(selected)
            .disabled(!self.writable)
            .on_click(cx.listener(move |dialog, _, w, cx| {
                dialog.toggle_status(value.clone(), w, cx);
            }))
    }

    fn footer(dialog: &Entity<Self>, cx: &App) -> gpui_kit::Div {
        let state = dialog.read(cx);
        let size = state.control_size();
        let writable = state.writable;
        let discard = dialog.downgrade();
        let apply = discard.clone();
        div()
            .flex()
            .justify_end()
            .gap_2()
            .w_full()
            .child(
                Button::new("filter-discard")
                    .with_size(size)
                    .label("Discard draft")
                    .disabled(!writable)
                    .on_click(move |_, w, cx| {
                        let _ = discard.update(cx, |dialog, cx| dialog.close(true, w, cx));
                    }),
            )
            .when(state.sheet, |footer| {
                footer.child(
                    Button::new("filter-apply")
                        .with_size(size)
                        .label("Apply")
                        .primary()
                        .on_click(move |_, w, cx| {
                            let _ = apply.update(cx, |dialog, cx| dialog.close(false, w, cx));
                        }),
                )
            })
    }
}

impl Render for FilterDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .capture_key_down(
                cx.listener(|dialog, event: &gpui_kit::KeyDownEvent, w, cx| {
                    if event.keystroke.key == "escape" {
                        dialog.close(false, w, cx);
                        cx.stop_propagation();
                    }
                }),
            );
        if !self.writable {
            body = body.child(status("View settings are read-only for your role."));
        }
        let (count, pending, search_failed) =
            self.owner.upgrade().map_or((0, false, false), |owner| {
                let table = owner.read(cx);
                (
                    table.match_count(cx),
                    table.search_task.is_some(),
                    table.search_failed,
                )
            });
        let mut count = count.to_string();
        if count.len() > 3 {
            count.insert(count.len() - 3, ',');
        }
        let result = format!("Showing {count} items");
        body = body
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().font_semibold().child("Quick filters"))
                    .when(!self.sheet, |header| {
                        header.child(
                            Button::new("close-filters")
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .accessibility_label("Close filters")
                                .on_click(cx.listener(|dialog, _, w, cx| {
                                    dialog.close(false, w, cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .id("filter-match-count")
                            .test_support()
                            .role(Role::Status)
                            .aria_label(result.clone())
                            .child(result),
                    )
                    .child(
                        Button::new("filter-clear")
                            .with_size(self.control_size())
                            .label("Clear all")
                            .ghost()
                            .disabled(!self.writable)
                            .on_click(cx.listener(|dialog, _, w, cx| {
                                dialog.draft = ViewFilters::default();
                                dialog.changed(w, cx);
                            })),
                    ),
            );
        if pending || self.preview.is_some() {
            body = body.child("Updating filters…");
        } else if search_failed {
            body = body
                .child(status("The filters could not be applied."))
                .child(
                    Button::new("filter-retry")
                        .label("Try again")
                        .with_size(self.control_size())
                        .on_click(cx.listener(|dialog, _, w, cx| dialog.changed(w, cx))),
                );
        }
        let mut options = div().flex().flex_col().gap_3();
        if let Some(status_choices) = &self.status_choices {
            let mut choices = div().flex().flex_col().gap_1p5().w(gpui_kit::rems(9.375));
            for choice in status_choices.iter().filter(|choice| choice.key != "empty") {
                let color = Hsla::parse_hex(&choice.color).unwrap_or(cx.theme().muted_foreground);
                choices = choices.child(self.status_choice(
                    key(format!("filter-status-{}", choice.key)).into(),
                    &choice.label,
                    Some(&choice.key),
                    Some(color),
                    cx,
                ));
            }
            choices = choices.child(self.status_choice(
                "filter-status-blank".into(),
                "Blank",
                None,
                None,
                cx,
            ));
            options = options
                .child(div().font_semibold().child(self.status_title.clone()))
                .child(choices);
        } else if self.status_request.is_some() {
            options = options.child(status("Loading status choices…"));
        } else if self.status_scope.is_some() {
            options = options
                .child(status("Status choices could not be loaded."))
                .child(
                    Button::new("filter-retry-status")
                        .label("Retry")
                        .with_size(self.control_size())
                        .on_click(
                            cx.listener(|dialog, _, w, cx| dialog.read_status_choices(w, cx)),
                        ),
                );
        }
        options = options.child(div().font_semibold().child("Groups")).child(
            Checkbox::new("filter-all-groups")
                .label(if cfg!(target_os = "android") {
                    if self.draft.group_ids.is_empty() {
                        "[x] All groups"
                    } else {
                        "[ ] All groups"
                    }
                } else {
                    "All groups"
                })
                .accessibility_label("All groups")
                .checked(self.draft.group_ids.is_empty())
                .disabled(!self.writable)
                .on_click(cx.listener(|dialog, _, w, cx| {
                    if !dialog.writable {
                        return;
                    }
                    dialog.draft.group_ids = if dialog.draft.group_ids.is_empty() {
                        dialog.groups.iter().map(|g| g.0.clone()).collect()
                    } else {
                        Vec::new()
                    };
                    dialog.changed(w, cx);
                })),
        );
        for (id, name) in &self.groups {
            let value = id.clone();
            let selected = self.draft.group_ids.is_empty() || self.draft.group_ids.contains(id);
            let last = selected && (self.groups.len() == 1 || self.draft.group_ids.len() == 1);
            options = options.child(
                Checkbox::new(key(format!("filter-group-{id}")))
                    .label(if cfg!(target_os = "android") {
                        format!("[{}] {name}", if selected { "x" } else { " " })
                    } else {
                        name.clone()
                    })
                    .accessibility_label(name.clone())
                    .checked(selected)
                    .disabled(!self.writable || last)
                    .on_click(cx.listener(move |dialog, _, w, cx| {
                        dialog.toggle_group(value.clone(), w, cx)
                    })),
            );
        }
        for id in self
            .draft
            .group_ids
            .iter()
            .filter(|id| !self.groups.iter().any(|g| &g.0 == *id))
        {
            let value = id.clone();
            options = options.child(
                Checkbox::new(key(format!("filter-group-{id}")))
                    .label(if cfg!(target_os = "android") {
                        "[x] Unavailable group"
                    } else {
                        "Unavailable group"
                    })
                    .accessibility_label("Unavailable group")
                    .checked(true)
                    .disabled(!self.writable)
                    .on_click(cx.listener(move |dialog, _, w, cx| {
                        dialog.draft.group_ids.retain(|id| id != &value);
                        dialog.changed(w, cx);
                    })),
            );
        }
        body.child(if self.sheet {
            options.into_any_element()
        } else {
            options
                .id("filter-options")
                .max_h(gpui_kit::rems(22.))
                .overflow_y_scroll()
                .into_any_element()
        })
    }
}

#[derive(Clone)]
struct SaveDraft {
    id: Uuid,
    name: String,
    filter: String,
    filters: ViewFilters,
    map_settings: Option<boardcraft_mobile_edit_client::ViewSettings>,
    kind: boardcraft_mobile_edit_client::ViewKind,
}

fn new_visual_settings(
    kind: boardcraft_mobile_edit_client::ViewKind,
    view: Uuid,
    columns: &[boardcraft_mobile_edit_client::BoardColumn],
) -> boardcraft_mobile_edit_client::ViewSettings {
    use boardcraft_mobile_edit_client::{ViewKind, ViewSettings};
    let mut settings = ViewSettings::default();
    let source = columns
        .iter()
        .filter(|column| match kind {
            ViewKind::Kanban | ViewKind::Charts => column.kind == ColumnKind::Status,
            ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt => {
                matches!(column.kind, ColumnKind::Date | ColumnKind::Timeline)
            }
            _ => false,
        })
        .min_by_key(|column| (column.position, column.id))
        .map(|column| column.id);
    match kind {
        ViewKind::Kanban => {
            settings.status_column_id = source;
            settings.group_by_column_id = source;
        }
        ViewKind::Calendar | ViewKind::Timeline | ViewKind::Gantt => {
            settings.date_column_id = source
        }
        ViewKind::Charts => {
            let mut widget = boardcraft_mobile_edit_client::ChartWidgetDefinition::default();
            widget.id = format!("{view}-chart");
            widget.name = "Chart".into();
            widget.kind = boardcraft_mobile_edit_client::ChartWidgetKind::Bar;
            widget.aggregation = boardcraft_mobile_edit_client::ChartAggregationKind::Count;
            widget.date_bucket = boardcraft_mobile_edit_client::ChartDateBucket::Week;
            widget.breakdown_column_id =
                Some(source.map_or_else(|| "$name".to_owned(), |id| id.to_string()));
            settings.chart_widgets.push(widget);
        }
        ViewKind::Map => {
            settings.configuration_note =
                Some("Choose a Location column in Settings to configure this map.".into())
        }
        _ => {}
    }
    settings
}

pub(super) struct ViewsDialog {
    owner: WeakEntity<Table>,
    binding: session::Session,
    board: Uuid,
    writable: bool,
    sheet: bool,
    name: Entity<InputState>,
    search: Entity<InputState>,
    scroll: gpui_kit::ScrollHandle,
    _search_events: Subscription,
    views: Vec<SavedView>,
    pending: bool,
    uncertain: Option<SaveDraft>,
    proposed: Uuid,
    creation_kind: Option<boardcraft_mobile_edit_client::ViewKind>,
    notice: String,
    generation: Uuid,
    request: Option<Task<()>>,
}

impl ViewsDialog {
    fn control_size(&self, cx: &App) -> gpui_kit::component::Size {
        if self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).presentation.is_touch())
        {
            gpui_kit::component::Size::Large
        } else {
            gpui_kit::component::Size::Medium
        }
    }
    fn access_error(&self, error: &EditError, cx: &mut Context<Self>) {
        if matches!(error, EditError::PermissionDenied | EditError::Missing) {
            let _ = self
                .owner
                .update(cx, |_, cx| cx.emit(AccessLost(error.clone())));
        }
    }

    fn accept_list(&mut self, views: Vec<SavedView>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = &self.uncertain {
            if let Some(saved) = views.iter().find(|view| view.id == draft.id) {
                let mut wanted = draft.filters.clone();
                wanted.status_values.sort();
                wanted.status_values.dedup();
                wanted.group_ids.sort();
                wanted.group_ids.dedup();
                let matches = if let Some(settings) = &draft.map_settings {
                    saved.shared
                        && saved.kind == draft.kind
                        && saved.settings.as_ref() == Some(settings)
                } else {
                    !saved.shared
                        && saved.kind == boardcraft_mobile_edit_client::ViewKind::Table
                        && saved.filter == draft.filter.trim()
                        && saved.filters == wanted
                };
                if saved.name == draft.name.trim() && matches {
                    self.notice = "View saved.".into();
                    self.uncertain = None;
                    self.proposed = Uuid::new_v4();
                    self.name.update(cx, |name, cx| name.set_value("", w, cx));
                } else {
                    self.notice = "This view request has different saved settings. Close and inspect the saved view.".into();
                }
            } else {
                self.uncertain = None;
                self.notice = "The view was not saved. Your name and filters are kept; choose Save view to try again.".into();
            }
        }
        self.views = views;
        self.pending = false;
        cx.notify();
    }

    fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.notice = "Loading views…".into();
        self.generation = Uuid::new_v4();
        let generation = self.generation;
        let binding = self.binding.clone();
        let board = self.board;
        self.request = Some(cx.spawn_in(w, async move |dialog, cx| {
            let result = session::list_views(&binding, board, cx.background_executor()).await;
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                if dialog.generation != generation {
                    return;
                }
                match result {
                    Ok(views) => {
                        dialog.notice.clear();
                        dialog.accept_list(views, w, cx);
                    }
                    Err(error) => {
                        dialog.pending = false;
                        dialog.notice =
                            "Views could not be read. Reload views to check the latest result."
                                .into();
                        dialog.access_error(&error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.uncertain.is_some() || !self.writable {
            return;
        }
        let name = self.name.read(cx).value().to_string();
        if name.trim().is_empty() {
            self.notice = "Enter a view name.".into();
            cx.notify();
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let table = owner.read(cx);
        if !table.read.is_editable() {
            return;
        }
        let draft = SaveDraft {
            id: self.proposed,
            name,
            filter: table.search.read(cx).value().to_string(),
            filters: table.view_filters.clone(),
            kind: table
                .map_view
                .as_ref()
                .map_or(boardcraft_mobile_edit_client::ViewKind::Table, |screen| {
                    screen.read(cx).kind()
                }),
            map_settings: table
                .map_view
                .as_ref()
                .map(|map| map.read(cx).settings_snapshot()),
        };
        self.uncertain = Some(draft.clone());
        self.pending = true;
        self.notice.clear();
        self.generation = Uuid::new_v4();
        let generation = self.generation;
        let binding = self.binding.clone();
        let board = self.board;
        self.request = Some(cx.spawn_in(w, async move |dialog, cx| {
            let result = if let Some(settings)=draft.map_settings.clone() {
                if draft.kind != boardcraft_mobile_edit_client::ViewKind::Map {
                    let input=boardcraft_mobile_edit_client::SaveVisualView::new(draft.id,draft.name.clone(),0,draft.kind,settings);
                    session::save_visual_view(&binding,board,&input,cx.background_executor()).await
                } else {
                    let input=boardcraft_mobile_edit_client::SaveMapView::new(draft.id,draft.name.clone(),0,settings);
                    session::save_map_view(&binding,board,&input,cx.background_executor()).await
                }
            }else{
                session::save_view(&binding, board, draft.id, &draft.name, &draft.filter, &draft.filters, cx.background_executor()).await
            };
            // A dropped response is ambiguous. Read the list once; never replay the POST.
            let result = match result {
                Ok(saved) => Ok(vec![saved]),
                Err(error) => {
                    let _ = dialog.update_in(cx, |dialog, _, cx| {
                        if dialog.generation == generation { dialog.access_error(&error, cx); }
                    });
                    session::list_views(&binding, board, cx.background_executor()).await
                }
            };
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                if dialog.generation != generation { return; }
                match result {
                    Ok(views) => {
                        // Merge the confirmed result into the list already shown in this dialog.
                        let mut combined = dialog.views.clone();
                        for view in views { combined.retain(|old| old.id != view.id); combined.push(view); }
                        dialog.accept_list(combined, w, cx);
                    }
                    Err(error) => {
                        dialog.pending = false;
                        dialog.notice = "The save result could not be checked. Your name and filters are kept. Reload views before saving again.".into();
                        dialog.access_error(&error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn add_visual(
        &mut self,
        kind: boardcraft_mobile_edit_client::ViewKind,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending || self.uncertain.is_some() || !self.writable {
            return;
        }
        if self.creation_kind.is_some_and(|previous| previous != kind) {
            self.proposed = Uuid::new_v4();
        }
        self.creation_kind = Some(kind);
        let label = match kind {
            boardcraft_mobile_edit_client::ViewKind::Calendar => "Calendar",
            boardcraft_mobile_edit_client::ViewKind::Timeline => "Timeline",
            boardcraft_mobile_edit_client::ViewKind::Gantt => "Gantt",
            boardcraft_mobile_edit_client::ViewKind::Kanban => "Kanban",
            boardcraft_mobile_edit_client::ViewKind::Charts => "Chart",
            boardcraft_mobile_edit_client::ViewKind::Form => "Form",
            _ => "Map",
        };
        let name = self.name.read(cx).value().trim().to_owned();
        let name = if name.is_empty()
            || matches!(
                kind,
                boardcraft_mobile_edit_client::ViewKind::Calendar
                    | boardcraft_mobile_edit_client::ViewKind::Timeline
                    | boardcraft_mobile_edit_client::ViewKind::Gantt
                    | boardcraft_mobile_edit_client::ViewKind::Charts
                    | boardcraft_mobile_edit_client::ViewKind::Form
            ) {
            label.to_owned()
        } else {
            name
        };
        let settings = self.owner.upgrade().map_or_else(
            boardcraft_mobile_edit_client::ViewSettings::default,
            |owner| {
                let owner = owner.read(cx);
                new_visual_settings(
                    kind,
                    self.proposed,
                    owner
                        .columns
                        .accepted
                        .as_ref()
                        .map_or(&[], |columns| columns.columns.as_slice()),
                )
            },
        );
        let draft = boardcraft_mobile_edit_client::SaveVisualView::new(
            self.proposed,
            name,
            0,
            kind,
            settings,
        );
        self.pending = true;
        self.notice = format!("Creating {label}\u{2026}");
        let (binding, board, id) = (self.binding.clone(), self.board, draft.id);
        self.request = Some(cx.spawn_in(w, async move |dialog, cx| {
            let result = if kind == boardcraft_mobile_edit_client::ViewKind::Map {
                let input = boardcraft_mobile_edit_client::SaveMapView::new(draft.id, draft.name.clone(), draft.expected_revision, draft.settings.clone());
                session::save_map_view(&binding, board, &input, cx.background_executor()).await
            } else {
                session::save_visual_view(&binding, board, &draft, cx.background_executor()).await
            };
            let result = match result {
                Ok(view) => Ok(view),
                Err(error) => session::list_views(&binding, board, cx.background_executor()).await
                    .and_then(|views| views.into_iter().find(|view| view.id == id).ok_or(error)),
            };
            let _ = dialog.update_in(cx, |dialog, w, cx| {
                dialog.pending = false;
                match result {
                    Ok(view) => {
                        dialog.views.retain(|old| old.id != view.id);
                        dialog.views.push(view.clone());
                        dialog.proposed = Uuid::new_v4();
                        dialog.notice.clear();
                        dialog.close(w, cx);
                        let _ = dialog.owner.update(cx, |_, cx| cx.emit(OpenView(view.id)));
                    }
                    Err(error) => {
                        dialog.notice = format!("The {label} could not be created. Your name is kept. Try again or reload views to check the result.");
                        dialog.access_error(&error, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let _ = self.owner.update(cx, |table, cx| {
            table.views_open = false;
            cx.notify();
        });
        if self.sheet {
            w.close_sheet(cx);
        } else {
            w.close_dialog(cx);
        }
    }

    fn apply(&mut self, view: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.close(w, cx);
        let _ = self.owner.update(cx, |_, cx| cx.emit(OpenView(view)));
    }

    fn open_main_table(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.close(w, cx);
        let _ = self
            .owner
            .update(cx, |_, cx| cx.emit(OpenBoard(self.board)));
    }
}

impl Render for ViewsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .capture_key_down(
                cx.listener(|dialog, event: &gpui_kit::KeyDownEvent, w, cx| {
                    if event.keystroke.key == "escape" {
                        dialog.close(w, cx);
                        cx.stop_propagation();
                    }
                }),
            );
        let (active, active_map) = self.owner.upgrade().map_or_else(
            || (None, None),
            |owner| {
                let table = owner.read(cx);
                (
                    table.view_name.clone(),
                    table.map_view.as_ref().map(|map| map.read(cx).view_id()),
                )
            },
        );
        let query = if self.sheet {
            body = body
                .child(
                    Input::new(&self.search)
                        .id("search-saved-views")
                        .aria_label("Search views"),
                )
                .child(div().font_semibold().child("Board views"));
            self.search.read(cx).value().trim().to_lowercase()
        } else {
            String::new()
        };
        let matches = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
        let mut choices =
            div()
                .id("saved-view-list")
                .flex()
                .flex_col()
                .gap_3()
                .when(!self.sheet, |choices| {
                    choices
                        .max_h(gpui_kit::rems(16.))
                        .track_scroll(&self.scroll)
                        .overflow_y_scroll()
                });
        let main =
            (self.sheet || active.is_some() || active_map.is_some()) && matches("Main table");
        let main_selected = active.is_none() && active_map.is_none();
        if main {
            choices = choices.child(
                Button::new("saved-main-table")
                    .with_size(self.control_size(cx))
                    .label("Main table")
                    .w_full()
                    .selected(main_selected)
                    .toggled(main_selected)
                    .children(main_selected.then_some(IconName::Check))
                    .disabled(self.pending)
                    .on_click(cx.listener(|dialog, _, w, cx| dialog.open_main_table(w, cx))),
            );
        }
        let mut views = self
            .views
            .iter()
            .filter(|view| matches(&view.name))
            .peekable();
        if views.peek().is_none() && !self.pending {
            if query.is_empty() {
                choices = choices.child(status("No saved views yet."));
            } else if !main {
                choices = choices.child(status("No matching views."));
            }
        }
        for view in views {
            let id = view.id;
            let selected = if view.kind != boardcraft_mobile_edit_client::ViewKind::Table {
                active_map == Some(view.id)
            } else {
                active_map.is_none() && active.as_deref() == Some(view.name.as_str())
            };
            choices = choices.child(
                Button::new(key(format!("saved-view-{id}")))
                    .with_size(self.control_size(cx))
                    .label(if view.shared {
                        format!("{} · Shared", view.name)
                    } else {
                        view.name.clone()
                    })
                    .w_full()
                    .selected(selected)
                    .toggled(selected)
                    .children(selected.then_some(IconName::Check))
                    .disabled(self.pending)
                    .on_click(cx.listener(move |dialog, _, w, cx| dialog.apply(id, w, cx))),
            );
        }
        body = body.child(choices);
        if self.writable {
            body = body
                .child(
                    Button::new("add-map-view")
                        .with_size(self.control_size(cx))
                        .label("Add Map")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(boardcraft_mobile_edit_client::ViewKind::Map, w, cx)
                        })),
                )
                .child(
                    Button::new("add-kanban-view")
                        .with_size(self.control_size(cx))
                        .label("Add Kanban")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(
                                boardcraft_mobile_edit_client::ViewKind::Kanban,
                                w,
                                cx,
                            )
                        })),
                )
                .child(
                    Button::new("add-calendar-view")
                        .with_size(self.control_size(cx))
                        .label("Add Calendar")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(
                                boardcraft_mobile_edit_client::ViewKind::Calendar,
                                w,
                                cx,
                            )
                        })),
                )
                .child(
                    Button::new("add-timeline-view")
                        .with_size(self.control_size(cx))
                        .label("Add Timeline")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(
                                boardcraft_mobile_edit_client::ViewKind::Timeline,
                                w,
                                cx,
                            )
                        })),
                )
                .child(
                    Button::new("add-gantt-view")
                        .with_size(self.control_size(cx))
                        .label("Add Gantt")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(boardcraft_mobile_edit_client::ViewKind::Gantt, w, cx)
                        })),
                )
                .child(
                    Button::new("add-charts-view")
                        .with_size(self.control_size(cx))
                        .label("Add Chart")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(
                                boardcraft_mobile_edit_client::ViewKind::Charts,
                                w,
                                cx,
                            )
                        })),
                )
                .child(
                    Button::new("add-form-view")
                        .with_size(self.control_size(cx))
                        .label("Add Form")
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| {
                            dialog.add_visual(boardcraft_mobile_edit_client::ViewKind::Form, w, cx)
                        })),
                )
                .child(div().font_semibold().child("Save current view"))
                .child(
                    Input::new(&self.name)
                        .id("view-name")
                        .aria_label("View name")
                        .disabled(self.pending || self.uncertain.is_some()),
                )
                .child(
                    Button::new("save-view")
                        .with_size(self.control_size(cx))
                        .label("Save view")
                        .primary()
                        .disabled(self.pending || self.uncertain.is_some())
                        .on_click(cx.listener(|dialog, _, w, cx| dialog.save(w, cx))),
                );
        }
        body.when(self.sheet, |body| body.flex_shrink_0())
            .child(status(self.notice.clone()))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("reload-views")
                            .with_size(self.control_size(cx))
                            .label("Reload views")
                            .disabled(self.pending)
                            .on_click(cx.listener(|dialog, _, w, cx| dialog.reload(w, cx))),
                    )
                    .child(
                        Button::new("close-views")
                            .with_size(self.control_size(cx))
                            .label("Close")
                            .disabled(self.pending)
                            .on_click(cx.listener(|dialog, _, w, cx| dialog.close(w, cx))),
                    ),
            )
    }
}

impl Table {
    #[cfg(test)]
    pub(crate) fn filters(&self) -> &ViewFilters {
        &self.view_filters
    }

    /// Mount the search, filters and first rows accepted for this saved view.
    pub(crate) fn mount_saved_view(
        &mut self,
        view: &SavedView,
        columns: Option<ColumnTable>,
        first: Option<TableWindow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_accepted_view(Some(view), w, cx);
        if view.kind != boardcraft_mobile_edit_client::ViewKind::Table {
            self.row_windows.invalidate();
            if let Some(columns) = columns {
                self.columns.accepted = Some(columns);
            }
            let mut columns = self
                .columns
                .accepted
                .as_ref()
                .map_or_else(Vec::new, |columns| {
                    columns.columns.iter().cloned().collect::<Vec<_>>()
                });
            columns.sort_by_key(|column| (column.position, column.id));
            let owner = cx.weak_entity();
            let binding = self.binding.clone();
            let board = self.board;
            let presentation = self.presentation;
            let actor = self
                .columns
                .accepted
                .as_ref()
                .map(|columns| columns.actor_id);
            let map = cx.new(|cx| {
                super::map::ViewScreen::new(
                    owner,
                    binding,
                    board,
                    view.clone(),
                    columns,
                    actor,
                    presentation,
                    cx,
                )
            });
            cx.observe(&map, |_, _, cx| cx.notify()).detach();
            map.update(cx, |map, cx| map.restore_draft(w, cx));
            self.map_view = Some(map);
            cx.notify();
            return;
        }
        self.map_view = None;
        if let Some(columns) = columns {
            self.mount_snapshot(Some((columns, None)), first, w, cx);
        } else {
            self.mount(w, cx);
        }
        cx.notify();
    }

    pub(crate) fn mount_main_view(
        &mut self,
        columns: Option<ColumnTable>,
        first: Option<row_windows::InitialRows>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.map_view = None;
        self.set_accepted_view(None, w, cx);
        if let Some(columns) = columns {
            self.mount_rows(w, cx);
            self.status.replace_snapshot(None, cx);
            self.set_column_structure(columns, first, w, cx);
        } else {
            self.mount(w, cx);
        }
        cx.notify();
    }

    fn set_accepted_view(
        &mut self,
        view: Option<&SavedView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = view.map_or("", |view| view.filter.as_str());
        self.search_task = None;
        self.search
            .update(cx, |search, cx| search.set_value(query.to_owned(), w, cx));
        self.search_task = None;
        self.result_search = if self.read.is_structure() {
            query.trim().to_owned()
        } else {
            query.trim().to_lowercase()
        };
        self.requested_filters = None;
        self.search_invalid = false;
        self.search_failed = false;
        self.view_filters = view.map_or_else(ViewFilters::default, |view| view.filters.clone());
        self.view_name = view.map(|view| view.name.clone());
        self.cancel_result_drag();
    }

    pub(super) fn matches_view_filters(&self, id: Uuid) -> bool {
        let Some(group) = self
            .read
            .groups()
            .iter()
            .find(|group| group.items().iter().any(|row| row.id == id))
        else {
            return false;
        };
        let filtered_status =
            self.view_filters.include_empty_status || !self.view_filters.status_values.is_empty();
        let cell = self
            .status
            .snapshot()
            .and_then(|table| table.cells.iter().find(|cell| cell.item_id == id));
        if filtered_status && cell.is_none() {
            return false;
        }
        self.view_filters
            .matches(cell.and_then(|cell| cell.value.as_deref()), group.id())
    }

    pub(super) fn filter_trigger(&self, blocked: bool, cx: &Context<Self>) -> AnyElement {
        let open = self.filter_dialog.is_some();
        let filters = self
            .filter_dialog
            .as_ref()
            .map(|dialog| &dialog.read(cx).draft)
            .or(self.requested_filters.as_ref())
            .unwrap_or(&self.view_filters);
        let active = filters.status_values.len() + usize::from(filters.include_empty_status);
        let button = Button::new("board-filter")
            .label(if active == 0 {
                "Filter".to_owned()
            } else {
                format!("Filter / {active}")
            })
            .track_focus(&self.filter_focus)
            .ghost()
            .small()
            .disabled(blocked && !open);
        if blocked && !open {
            return button.into_any_element();
        }
        let owner = cx.weak_entity();
        Popover::new("board-filter-popover")
            .open(open)
            .trigger(button)
            .on_open_change(move |open, w, cx| {
                let Some(owner) = owner.upgrade() else {
                    return;
                };
                if *open {
                    owner.update(cx, |table, cx| table.open_filters(w, cx));
                } else if let Some(dialog) = owner.read(cx).filter_dialog.clone() {
                    dialog.update(cx, |dialog, cx| dialog.close(false, w, cx));
                }
            })
            .when_some(self.filter_dialog.clone(), |popover, dialog| {
                popover.content(move |_, _, cx| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .w(gpui_kit::rems(22.))
                        .child(dialog.clone())
                        .child(FilterDialog::footer(&dialog, cx))
                })
            })
            .into_any_element()
    }

    pub(super) fn open_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(map) = self.map_view.clone() {
            w.defer(cx, move |w, cx| {
                map.update(cx, |map, cx| {
                    map.open_section(super::map::Section::Filters, w, cx)
                })
            });
            return;
        }
        if self.view_actions_blocked(cx) || self.read.is_name_only() {
            return;
        }
        let structured = self.read.is_structure();
        let sheet = self.presentation.is_touch();
        let status = self.status.snapshot();
        let legacy_statuses = (!structured).then(|| {
            let cells: HashMap<_, _> = status
                .into_iter()
                .flat_map(|status| &status.cells)
                .map(|cell| (cell.item_id, &cell.value))
                .collect();
            let search = &self.result_search;
            self.read
                .groups()
                .iter()
                .flat_map(|group| {
                    let cells = &cells;
                    group.items().iter().filter_map(move |row| {
                        let value = cells.get(&row.id)?;
                        (search.is_empty() || row.title.to_lowercase().contains(search))
                            .then(|| (group.id().to_owned(), (*value).clone()))
                    })
                })
                .collect()
        });
        let status_column = self.columns.accepted.as_ref().and_then(|columns| {
            columns
                .columns
                .iter()
                .find(|column| column.kind == ColumnKind::Status)
        });
        let status_title = status_column
            .map(|column| column.title.clone())
            .or_else(|| status.map(|status| status.title.clone()))
            .unwrap_or_else(|| "Status".to_owned());
        let status_scope =
            status_column.map(|column| (self.binding.clone(), self.board, column.id));
        let owner = cx.entity();
        let filters = self
            .requested_filters
            .as_ref()
            .unwrap_or(&self.view_filters);
        let dialog = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            FilterDialog {
                owner: owner.downgrade(),
                baseline: filters.clone(),
                draft: filters.clone(),
                writable: self.read.is_editable(),
                sheet,
                groups: self
                    .read
                    .groups()
                    .iter()
                    .map(|g| (g.id().to_owned(), g.name().to_owned()))
                    .collect(),
                legacy_statuses,
                status_title,
                status_scope,
                status_choices: status.map(|status| status.choices.clone()),
                status_request: None,
                closed: false,
                preview: None,
            }
        });
        self.filter_dialog = Some(dialog.clone());
        self.configure_text_cells(cx);
        if status.is_none() {
            dialog.update(cx, |dialog, cx| dialog.read_status_choices(w, cx));
        }
        if sheet {
            w.open_sheet_at(Placement::Bottom, cx, move |sheet, _, cx| {
                let closed = dialog.downgrade();
                sheet
                    .title("Filters")
                    .size(gpui_kit::px(560.))
                    .rounded(gpui_kit::px(24.))
                    .overflow_hidden()
                    .overlay_closable(true)
                    .child(dialog.clone())
                    .footer(FilterDialog::footer(&dialog, cx))
                    .on_close(move |_, w, cx| {
                        let _ = closed.update(cx, |dialog, cx| dialog.finish(false, w, cx));
                    })
            });
        }
        cx.notify();
    }

    pub(crate) fn saved_view_labels(&self, cx: &App) -> Vec<(Uuid, String)> {
        self.saved_views.as_ref().map_or_else(Vec::new, |dialog| {
            dialog
                .read(cx)
                .views
                .iter()
                .map(|view| (view.id, view.name.clone()))
                .collect()
        })
    }

    fn saved_views_model(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Entity<ViewsDialog> {
        if let Some(dialog) = &self.saved_views {
            dialog.clone()
        } else {
            let owner = cx.weak_entity();
            let dialog = cx.new(|cx| {
                let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search views"));
                let search_events =
                    cx.subscribe(&search, |dialog: &mut ViewsDialog, _, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            dialog.scroll.set_offset(Default::default());
                            cx.notify();
                        }
                    });
                ViewsDialog {
                    owner,
                    binding: self.binding.clone(),
                    board: self.board,
                    writable: self.read.is_editable(),
                    sheet: false,
                    name: cx.new(|cx| InputState::new(w, cx).placeholder("View name")),
                    search,
                    scroll: gpui_kit::ScrollHandle::new(),
                    _search_events: search_events,
                    views: Vec::new(),
                    pending: false,
                    uncertain: None,
                    proposed: Uuid::new_v4(),
                    creation_kind: None,
                    notice: String::new(),
                    generation: Uuid::new_v4(),
                    request: None,
                }
            });
            cx.observe(&dialog, |_, _, cx| cx.notify()).detach();
            self.saved_views = Some(dialog.clone());
            dialog
        }
    }

    #[cfg(not(test))]
    pub(super) fn load_saved_views(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let dialog = self.saved_views_model(w, cx);
        dialog.update(cx, |dialog, cx| dialog.reload(w, cx));
    }

    pub(crate) fn open_views(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.view_actions_blocked(cx) || self.read.is_name_only() {
            return;
        }
        self.views_focus.focus(w, cx);
        let dialog = self.saved_views_model(w, cx);
        self.views_open = true;
        let touch = self.presentation.is_touch();
        dialog.update(cx, |dialog, cx| {
            dialog.writable = self.read.is_editable();
            dialog.sheet = touch;
            if touch {
                dialog
                    .search
                    .update(cx, |search, cx| search.set_value("", w, cx));
            }
            dialog.scroll.set_offset(Default::default());
            cx.notify();
        });
        #[cfg(not(test))]
        dialog.update(cx, |dialog, cx| dialog.reload(w, cx));
        if touch {
            let owner = cx.weak_entity();
            w.open_sheet_at(Placement::Bottom, cx, move |sheet, _, _| {
                let owner = owner.clone();
                sheet
                    .title("Views")
                    .size(gpui_kit::px(560.))
                    .rounded(gpui_kit::px(24.))
                    .overflow_hidden()
                    .overlay_closable(true)
                    .child(
                        div()
                            .flex_shrink_0()
                            .pb(gpui_kit::px(24.))
                            .child(dialog.clone()),
                    )
                    .on_close(move |_, _, cx| {
                        let _ = owner.update(cx, |table, cx| {
                            table.views_open = false;
                            cx.notify();
                        });
                    })
            });
        } else {
            let owner = cx.weak_entity();
            w.open_dialog(cx, move |shell, _, cx| {
                let owner = owner.clone();
                shell
                    .title("Saved views")
                    .overlay_closable(false)
                    .keyboard(false)
                    .close_button(!dialog.read(cx).pending)
                    .child(dialog.clone())
                    .on_close(move |_, _, cx| {
                        let _ = owner.update(cx, |table, cx| {
                            table.views_open = false;
                            cx.notify();
                        });
                    })
            });
        }
        cx.notify();
    }

    /// Both add-view entry points open the shared view chooser.
    pub(crate) fn add_view(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.busy() || !self.read.is_editable() || self.read.is_name_only() {
            return;
        }
        self.open_views(w, cx);
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::groups::tests::visit_titles;
    use boardcraft_mobile_edit_client::StatusCell;
    use gpui_kit::{
        TestAppContext,
        test::{TestEventExt, TestWindowExt},
    };

    #[test]
    fn date_view_creation_uses_first_date_or_timeline_and_keeps_missing_setup_explicit() {
        use boardcraft_mobile_edit_client::{BoardColumn, ViewKind};
        let column = |id: u128, kind: &str, position: i64| -> BoardColumn {
            serde_json::from_value(serde_json::json!({"id":Uuid::from_u128(id),"title":kind,"kind":kind,"position":position,"width":160,"revision":1})).unwrap()
        };
        let columns = vec![
            column(1, "status", 0),
            column(2, "date", 2),
            column(3, "timeline", 1),
        ];
        for kind in [ViewKind::Calendar, ViewKind::Timeline, ViewKind::Gantt] {
            let settings = new_visual_settings(kind, Uuid::from_u128(9), &columns);
            assert_eq!(settings.date_column_id, Some(Uuid::from_u128(3)));
            assert_eq!(settings.end_date_column_id, None);
            assert_eq!(settings.configuration_note, None);
            let missing = new_visual_settings(kind, Uuid::from_u128(9), &columns[..1]);
            assert_eq!(missing.date_column_id, None);
            assert_eq!(missing.configuration_note, None);
        }
        let kanban = new_visual_settings(ViewKind::Kanban, Uuid::from_u128(9), &columns);
        assert_eq!(kanban.status_column_id, Some(Uuid::from_u128(1)));
        assert_eq!(kanban.group_by_column_id, kanban.status_column_id);
    }

    #[test]
    fn chart_creation_uses_one_stable_bar_widget_and_canonical_name_breakdown() {
        use boardcraft_mobile_edit_client::{
            ChartAggregationKind, ChartDateBucket, ChartWidgetKind, ViewKind,
        };
        let view = Uuid::from_u128(29);
        let columns: Vec<boardcraft_mobile_edit_client::BoardColumn> = serde_json::from_value(serde_json::json!([
            {"id":Uuid::from_u128(3),"title":"Later status","kind":"status","position":3,"width":160,"revision":1},
            {"id":Uuid::from_u128(4),"title":"First status","kind":"status","position":1,"width":160,"revision":1}
        ])).unwrap();
        let settings = new_visual_settings(ViewKind::Charts, view, &columns);
        assert_eq!(settings.chart_widgets.len(), 1);
        let widget = &settings.chart_widgets[0];
        assert_eq!(widget.id, format!("{view}-chart"));
        assert_eq!(widget.name, "Chart");
        assert_eq!(widget.kind, ChartWidgetKind::Bar);
        assert_eq!(widget.aggregation, ChartAggregationKind::Count);
        assert_eq!(widget.date_bucket, ChartDateBucket::Week);
        assert_eq!(
            widget.breakdown_column_id,
            Some(Uuid::from_u128(4).to_string())
        );
        assert!(!widget.include_empty && !widget.include_subitems);
        assert_eq!(settings.configuration_note, None);
        let fallback = new_visual_settings(ViewKind::Charts, view, &[]);
        assert_eq!(
            fallback.chart_widgets[0].breakdown_column_id.as_deref(),
            Some("$name")
        );
        assert_eq!(fallback.chart_widgets[0].id, widget.id);
    }

    fn statuses() -> StatusTable {
        StatusTable {
            column_id: Uuid::from_u128(500),
            title: "Status".into(),
            choices: vec![StatusChoice {
                key: "done".into(),
                label: "Done".into(),
                color: "#00c875".into(),
                state: 0,
            }],
            cells: vec![
                StatusCell {
                    item_id: Uuid::from_u128(59),
                    revision: 1,
                    value: Some("done".into()),
                },
                StatusCell {
                    item_id: Uuid::from_u128(61),
                    revision: 1,
                    value: None,
                },
            ],
        }
    }

    fn advance(cx: &mut TestAppContext, millis: u64) {
        cx.run_until_parked();
        cx.background_executor
            .advance_clock(Duration::from_millis(millis));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn quick_filters_preview_after_200ms_and_discard_restores_opening_filters(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        let sketch = Uuid::from_u128(61);
        let ink_text = format!("text-cell-{}-{}", Uuid::from_u128(501), Uuid::from_u128(59));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.accept_columns(super::super::columns::tests::snapshot(160), w, cx);
                table.status.accept(statuses(), cx);
            });
            w.render_frame(cx);
            w.click(format!("check-{sketch}"), cx);
            w.click("add-input-g-b", cx);
            w.input("Unsubmitted item", cx);
            w.click("board-filter", cx);
            assert_eq!(w.find(ink_text.clone()).disabled(), Some(true));
            assert_eq!(
                w.find("filter-match-count").label(),
                Some("Showing 2 items")
            );
            assert_eq!(w.find("filter-status-done").label(), Some("Done (1)"));
            w.click("filter-status-done", cx);
            assert_eq!(table.read(cx).view_filters, ViewFilters::default());
        })
        .unwrap();
        advance(cx, 199);
        cx.update(|cx| assert_eq!(table.read(cx).view_filters, ViewFilters::default()));
        advance(cx, 1);
        cx.update_window(handle, |_, w, cx| {
            assert_eq!(table.read(cx).view_filters.status_values, ["done"]);
            assert_eq!(
                w.find("filter-match-count").label(),
                Some("Showing 1 items")
            );
            w.click("close-filters", cx);
            assert_ne!(w.find(ink_text).disabled(), Some(true));
            assert_eq!(w.find("board-filter").focused(), Some(true));
            assert_eq!(w.find("board-filter").label(), Some("Filter / 1"));
            assert!(w.try_find(format!("item-{sketch}")).is_none());
            assert_eq!(table.read(cx).selection, [sketch]);
            assert_eq!(
                table.read(cx).entries["g-b"].input.read(cx).value(),
                "Unsubmitted item"
            );
        })
        .unwrap();
        advance(cx, 200);
        cx.update_window(handle, |_, w, cx| {
            w.click("board-filter", cx);
            w.click("filter-status-blank", cx);
            assert!(
                table
                    .read(cx)
                    .filter_dialog
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .draft
                    .include_empty_status
            );
        })
        .unwrap();
        advance(cx, 200);
        cx.update_window(handle, |_, w, cx| {
            assert!(table.read(cx).view_filters.include_empty_status);
            assert!(table.read(cx).view_filters.status_values.is_empty());
            w.click("filter-discard", cx);
            assert_eq!(table.read(cx).view_filters.status_values, ["done"]);
            assert!(!table.read(cx).view_filters.include_empty_status);
            assert_eq!(table.read(cx).selection, [sketch]);
        })
        .unwrap();
        advance(cx, 300);
        cx.update(|cx| assert_eq!(table.read(cx).view_filters.status_values, ["done"]));
    }

    #[gpui_kit::test]
    fn touch_filters_sheet_commits_the_current_choice_on_apply_and_close(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(crate::UiPresentation::Mobile, cx);
                table.status.accept(statuses(), cx);
                table.open_filters(w, cx);
            });
            w.render_frame(cx);
            assert!(w.has_active_sheet(cx));
            w.click("filter-status-done", cx);
            w.click("filter-apply", cx);
            assert!(!w.has_active_sheet(cx));
            assert!(table.read(cx).filter_dialog.is_none());
            assert_eq!(table.read(cx).view_filters.status_values, ["done"]);

            table.update(cx, |table, cx| table.open_filters(w, cx));
            w.render_frame(cx);
            assert_eq!(
                w.find("filter-match-count").label(),
                Some("Showing 1 items")
            );
            w.click("filter-clear", cx);
            w.within("sheet-content").click("close", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            assert!(!w.has_active_sheet(cx));
            assert!(table.read(cx).filter_dialog.is_none());
            assert_eq!(table.read(cx).view_filters, ViewFilters::default());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn touch_views_opens_the_bottom_sheet_and_closing_it_clears_the_block(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(crate::UiPresentation::Mobile, cx)
            });
            w.render_frame(cx);
            table.update(cx, |table, cx| table.open_views(w, cx));
            w.render_frame(cx);
            assert!(table.read(cx).views_open);
            assert!(table.read(cx).busy());
            assert!(w.has_active_sheet(cx));
            let dialog = table.read(cx).saved_views.clone().unwrap();
            let recent_id = Uuid::from_u128(700);
            let archived_id = Uuid::from_u128(701);
            dialog.update(cx, |dialog, cx| {
                for (id, name) in [
                    (recent_id, "Recent sketches"),
                    (archived_id, "Archived work"),
                ] {
                    dialog.views.push(SavedView {
                        issues: Vec::new(),
                        id,
                        kind: boardcraft_mobile_edit_client::ViewKind::Table,
                        settings: None,
                        revision: 1,
                        name: name.into(),
                        filter: String::new(),
                        shared: false,
                        owner: Uuid::from_u128(900),
                        filters: ViewFilters::default(),
                    });
                }
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find("saved-main-table").is_some());
            w.click("search-saved-views", cx);
            w.input("SKETCH", cx);
            w.render_frame(cx);
            assert!(w.try_find(format!("saved-view-{recent_id}")).is_some());
            assert!(w.try_find(format!("saved-view-{archived_id}")).is_none());
            assert!(w.try_find("saved-main-table").is_none());
            assert!(w.try_find("close-views").is_some());
            w.scroll(
                "search-saved-views",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-900.),
                )),
                cx,
            );
            w.click("close-views", cx);
            w.render_frame(cx);
            assert!(!table.read(cx).views_open);
            assert!(!table.read(cx).busy());
            assert!(!w.has_active_sheet(cx));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn touch_view_catalog_keeps_creation_and_close_reachable_with_many_views(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.simulate_window_resize(
            handle,
            gpui_kit::size(gpui_kit::px(360.), gpui_kit::px(820.)),
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.set_presentation(crate::UiPresentation::Mobile, cx);
                let dialog = table.saved_views_model(w, cx);
                dialog.update(cx, |dialog, cx| {
                    dialog.views = (1..=8)
                        .map(|n| SavedView {
                            issues: Vec::new(),
                            id: Uuid::from_u128(700 + n),
                            name: format!("Saved view {n}"),
                            filter: String::new(),
                            shared: false,
                            owner: Uuid::from_u128(900),
                            filters: ViewFilters::default(),
                            kind: boardcraft_mobile_edit_client::ViewKind::Table,
                            settings: None,
                            revision: 1,
                        })
                        .collect();
                    cx.notify();
                });
                table.open_views(w, cx);
            });
            w.render_frame(cx);
            assert!(
                w.find(format!("saved-view-{}", Uuid::from_u128(701)))
                    .visible()
            );
            w.scroll(
                "search-saved-views",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-300.),
                )),
                cx,
            );
            w.render_frame(cx);
            let last = format!("saved-view-{}", Uuid::from_u128(708));
            assert!(w.find(last.clone()).visible());
            w.scroll(
                last,
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-200.),
                )),
                cx,
            );
            w.render_frame(cx);
            assert!(w.find("add-kanban-view").visible());
            assert!(w.find("add-calendar-view").visible());
            assert!(w.find("add-timeline-view").visible());
            assert!(w.find("add-gantt-view").visible());
            w.scroll(
                "add-gantt-view",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                    gpui_kit::px(0.),
                    gpui_kit::px(-900.),
                )),
                cx,
            );
            assert!(w.find("add-charts-view").visible());
            assert!(w.find("close-views").visible());
            w.click("close-views", cx);
            assert!(!table.read(cx).views_open);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn visual_views_with_the_same_name_select_only_the_active_identity(cx: &mut TestAppContext) {
        use std::{cell::RefCell, rc::Rc};
        let first: SavedView = serde_json::from_value(serde_json::json!({
            "id":Uuid::from_u128(701), "name":"Map", "kind":"map", "settings":{},
            "revision":1, "shared":true, "owner":Uuid::from_u128(900), "filter":"", "filters":{}
        }))
        .unwrap();
        let mut second = first.clone();
        second.id = Uuid::from_u128(702);
        let mut table_view = first.clone();
        table_view.id = Uuid::from_u128(703);
        table_view.kind = boardcraft_mobile_edit_client::ViewKind::Table;
        table_view.settings = None;
        table_view.shared = false;
        let mut kanban_view = first.clone();
        kanban_view.id = Uuid::from_u128(704);
        kanban_view.kind = boardcraft_mobile_edit_client::ViewKind::Kanban;
        let mut calendar_view = first.clone();
        calendar_view.id = Uuid::from_u128(705);
        calendar_view.kind = boardcraft_mobile_edit_client::ViewKind::Calendar;
        let views = vec![
            first.clone(),
            second.clone(),
            kanban_view.clone(),
            calendar_view.clone(),
            table_view.clone(),
        ];
        cx.update(|cx| cx.set_reduce_motion(true));
        for presentation in [
            crate::UiPresentation::Desktop,
            crate::UiPresentation::Mobile,
        ] {
            let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
            let opened = Rc::new(RefCell::new(Vec::new()));
            let observed = opened.clone();
            let _events = cx.update(|cx| {
                cx.subscribe(&table, move |_, event: &OpenView, _| {
                    observed.borrow_mut().push(event.0);
                })
            });
            cx.update_window(handle, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.set_presentation(presentation, cx);
                    table.mount_saved_view(&first, None, None, w, cx);
                });
            })
            .unwrap();
            cx.run_until_parked();
            for (active, next) in [
                (&first, &second),
                (&second, &kanban_view),
                (&kanban_view, &calendar_view),
                (&calendar_view, &table_view),
            ] {
                cx.update_window(handle, |_, w, cx| {
                    table.update(cx, |table, cx| {
                        let dialog = table.saved_views_model(w, cx);
                        dialog.update(cx, |dialog, cx| {
                            dialog.views = views.clone();
                            cx.notify();
                        });
                        table.open_views(w, cx);
                    });
                    w.render_frame(cx);
                    for view in &views {
                        assert_eq!(
                            w.find(format!("saved-view-{}", view.id)).checked(),
                            Some(view.id == active.id),
                            "identically named Map, Kanban, Calendar and Table choices must not share selection"
                        );
                    }
                    assert_eq!(w.find("saved-main-table").checked(), Some(false));
                    let target = format!("saved-view-{}", next.id);
                    if presentation.is_touch() && !w.find(target.clone()).visible() {
                        w.scroll("search-saved-views", gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-200.))), cx);
                    }
                    assert!(w.find(target.clone()).visible());
                    w.click(target, cx);
                })
                .unwrap();
                cx.run_until_parked();
                assert_eq!(opened.borrow().last(), Some(&next.id));
                cx.update_window(handle, |_, w, cx| {
                    table.update(cx, |table, cx| {
                        table.mount_saved_view(next, None, None, w, cx)
                    });
                })
                .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(handle, |_, w, cx| {
                table.update(cx, |table, cx| table.open_views(w, cx));
                w.render_frame(cx);
                assert!(table.read(cx).map_view.is_none());
                for view in &views {
                    assert_eq!(
                        w.find(format!("saved-view-{}", view.id)).checked(),
                        Some(view.id == table_view.id),
                        "legacy Table name selection stays active without selecting same-name Maps"
                    );
                }
                if presentation.is_touch() {
                    w.scroll(
                        "search-saved-views",
                        gpui_kit::ScrollDelta::Pixels(gpui_kit::point(
                            gpui_kit::px(0.),
                            gpui_kit::px(-900.),
                        )),
                        cx,
                    );
                }
                assert!(w.find("close-views").visible());
                w.click("close-views", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }

    #[gpui_kit::test]
    fn escape_flushes_preview_and_group_filter_keeps_last_group(cx: &mut TestAppContext) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| table.status.accept(statuses(), cx));
            w.render_frame(cx);
            w.click("board-filter", cx);
            w.press("escape", cx);
            assert!(table.read(cx).filter_dialog.is_none());
            assert_eq!(w.find("board-filter").focused(), Some(true));
            w.click("board-filter", cx);
            w.click("filter-group-g-a", cx);
            assert_eq!(w.find("filter-group-g-b").disabled(), Some(true));
            w.press("escape", cx);
            assert!(table.read(cx).filter_dialog.is_none());
            assert_eq!(table.read(cx).view_filters.group_ids, ["g-b"]);
            assert!(w.try_find("heading-g-a").is_none());
            assert!(w.try_find("heading-g-b").is_some());
            assert_eq!(w.find("board-filter").focused(), Some(true));
        })
        .unwrap();
        advance(cx, 300);
        cx.update_window(handle, |_, w, cx| {
            w.click("board-filter", cx);
            w.click("filter-clear", cx);
            let outside = gpui_kit::point(gpui_kit::px(100.), gpui_kit::px(60.));
            w.pointer_down(outside, gpui_kit::MouseButton::Left, cx);
            w.pointer_up(outside, gpui_kit::MouseButton::Left, cx);
            assert!(table.read(cx).filter_dialog.is_none());
            assert_eq!(table.read(cx).view_filters, ViewFilters::default());
            assert!(w.try_find("heading-g-a").is_some());

            table.update(cx, |table, cx| {
                table.apply_view_filters(
                    ViewFilters {
                        status_values: vec!["done".into()],
                        group_ids: vec!["g-b".into()],
                        ..Default::default()
                    },
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            w.click("review-board-search-filters", cx);
            assert_eq!(
                w.find("filter-match-count").label(),
                Some("Showing 0 items")
            );
            w.click("filter-clear", cx);
            w.click("close-filters", cx);
            assert_eq!(table.read(cx).view_filters, ViewFilters::default());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn readonly_filters_and_saved_shared_view_preserve_drafts_and_unknown_blank(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, false, ["Ink", "Sketch"]);
        let saved = SavedView {
            issues: Vec::new(),
            id: Uuid::from_u128(700),
            kind: boardcraft_mobile_edit_client::ViewKind::Table,
            settings: None,
            revision: 1,
            name: "Blank sketches".into(),
            filter: "Sketch".into(),
            shared: true,
            owner: Uuid::from_u128(900),
            filters: ViewFilters {
                include_empty_status: true,
                ..Default::default()
            },
        };
        let id = saved.id;
        let opened = Rc::new(RefCell::new(None));
        let _subscription = cx.update(|cx| {
            let opened = opened.clone();
            cx.subscribe(&table, move |_, event: &OpenView, _| {
                *opened.borrow_mut() = Some(event.0);
            })
        });
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("board-filter", cx);
            assert_eq!(w.find("filter-all-groups").disabled(), Some(true));
            assert_eq!(w.find("filter-clear").disabled(), Some(true));
            w.press("escape", cx);
            w.click("board-views", cx);
            assert!(w.try_find("save-view").is_none());
            assert!(w.try_find("saved-main-table").is_none());
            let dialog = table.read(cx).saved_views.clone().unwrap();
            dialog.update(cx, |dialog, cx| {
                dialog.views.push(saved.clone());
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("saved-view-{id}")).label(),
                Some("Blank sketches · Shared")
            );
            w.click(format!("saved-view-{id}"), cx);
            assert!(table.read(cx).result_search.is_empty());
            assert!(!table.read(cx).views_open);
            table.update(cx, |table, cx| {
                table.mount_saved_view(&saved, None, None, w, cx);
            });
            assert_eq!(table.read(cx).result_search, "sketch");
            assert!(
                table.read(cx).matching_order(cx).is_empty(),
                "unread Status cells are not known Blank values"
            );
            table.update(cx, |table, cx| table.status.accept(statuses(), cx));
            assert_eq!(table.read(cx).matching_order(cx), [Uuid::from_u128(61)]);
            w.click("board-views", cx);
            assert!(w.try_find(format!("saved-view-{id}")).is_some());
            assert_eq!(w.find("saved-main-table").label(), Some("Main table"));
        })
        .unwrap();
        assert_eq!(*opened.borrow(), Some(id));
    }

    #[gpui_kit::test]
    fn saved_view_validation_and_uncertain_read_keep_name_until_request_is_confirmed(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = visit_titles(cx, true, ["Ink", "Sketch"]);
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.click("board-views", cx);
            w.click("save-view", cx);
            let dialog = table.read(cx).saved_views.clone().unwrap();
            assert_eq!(dialog.read(cx).notice, "Enter a view name.");
            assert!(!dialog.read(cx).pending);
            w.click("view-name", cx);
            w.input("My current view", cx);
            w.click("close-views", cx);
            w.click("board-views", cx);
            assert_eq!(w.find("view-name").value(), Some("My current view"));
            let original = dialog.read(cx).proposed;
            dialog.update(cx, |dialog, cx| {
                dialog.uncertain = Some(SaveDraft {
                    id: original,
                    name: "My current view".into(),
                    filter: "Sketch".into(),
                    filters: ViewFilters::default(),
                    map_settings: None,
                    kind: boardcraft_mobile_edit_client::ViewKind::Table,
                });
                dialog.accept_list(Vec::new(), w, cx);
                assert!(dialog.uncertain.is_none());
                assert_eq!(dialog.proposed, original);
                assert_eq!(dialog.name.read(cx).value(), "My current view");
                dialog.uncertain = Some(SaveDraft {
                    id: original,
                    name: "My current view".into(),
                    filter: "Sketch".into(),
                    filters: ViewFilters::default(),
                    map_settings: None,
                    kind: boardcraft_mobile_edit_client::ViewKind::Table,
                });
                dialog.accept_list(
                    vec![SavedView {
                        issues: Vec::new(),
                        id: original,
                        kind: boardcraft_mobile_edit_client::ViewKind::Table,
                        settings: None,
                        revision: 1,
                        name: "My current view".into(),
                        filter: "Sketch".into(),
                        filters: ViewFilters::default(),
                        shared: false,
                        owner: Uuid::from_u128(900),
                    }],
                    w,
                    cx,
                );
                assert!(dialog.uncertain.is_none());
                assert_ne!(dialog.proposed, original);
                assert_eq!(dialog.name.read(cx).value(), "");
                assert_eq!(dialog.notice, "View saved.");
                assert!(
                    dialog.request.is_none(),
                    "reconciliation must not schedule a replay"
                );
                let map_id = dialog.proposed;
                dialog.uncertain = Some(SaveDraft {
                    id: map_id,
                    name: "Map preview".into(),
                    kind: boardcraft_mobile_edit_client::ViewKind::Map,
                    filter: String::new(),
                    filters: ViewFilters::default(),
                    map_settings: Some(serde_json::from_value(serde_json::json!({"location_column_id":Uuid::from_u128(501),"configuration_note":"Review copied settings"})).unwrap()),
                });
                dialog.accept_list(
                    vec![SavedView {
                        issues: Vec::new(),
                        id: map_id,
                        kind: boardcraft_mobile_edit_client::ViewKind::Map,
                        settings: Some(serde_json::from_value(serde_json::json!({"location_column_id":Uuid::from_u128(501),"configuration_note":"Review copied settings"})).unwrap()),
                        revision: 1,
                        name: "Map preview".into(),
                        filter: String::new(),
                        filters: ViewFilters::default(),
                        shared: true,
                        owner: Uuid::from_u128(900),
                    }],
                    w,
                    cx,
                );
                assert!(dialog.uncertain.is_none());
                assert_eq!(dialog.notice, "View saved.");
                assert_ne!(dialog.proposed, map_id);
                assert!(dialog.request.is_none());
            });
        })
        .unwrap();
    }
}
