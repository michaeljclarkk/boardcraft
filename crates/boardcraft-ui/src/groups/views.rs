//! Canonical board-view mounting and the shared catalogue.
use super::*;
use boardcraft_mobile_edit_client::{ColumnKind, SavedView, TableWindow};
use gpui_kit::{AnyElement, base::StyledExt, component::button::ButtonVariants};

mod catalogue;
pub(super) use catalogue::ViewsDialog;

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
            let initial_today = self
                .columns
                .accepted
                .as_ref()
                .and_then(|columns| columns.user_presentation.calendar_today())
                .map(str::to_owned);
            let loading_total = Some(
                self.read
                    .groups()
                    .iter()
                    .map(|group| group.root_count())
                    .sum(),
            );
            let week_start = self
                .columns
                .accepted
                .as_ref()
                .and_then(|columns| columns.user_presentation.calendar_week_start());
            let map = cx.new(|cx| {
                let mut screen = super::map::ViewScreen::new(
                    owner,
                    binding,
                    board,
                    view.clone(),
                    columns,
                    actor,
                    presentation,
                    cx,
                );
                screen.initialize_date_month(initial_today.as_deref(), week_start, loading_total);
                screen
            });
            cx.observe(&map, |_, _, cx| cx.notify()).detach();
            map.update(cx, |map, cx| map.restore_draft(w, cx));
            self.map_view = Some(map);
            cx.notify();
            return;
        }
        if let Some(columns) = columns {
            self.columns.accepted = Some(columns.clone());
            self.mount_table_settings(view, w, cx);
            self.mount_snapshot(Some((columns, None)), first, w, cx);
        } else {
            self.mount_table_settings(view, w, cx);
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
        let query = view.map_or("", |view| {
            view.settings
                .as_ref()
                .map_or(view.filter.as_str(), |settings| settings.search.as_str())
        });
        self.search_task = None;
        self.search
            .update(cx, |search, cx| search.set_value(query.to_owned(), w, cx));
        self.search_task = None;
        self.result_search = if self.read.is_structure() {
            query.trim().to_owned()
        } else {
            query.trim().to_lowercase()
        };
        self.search_invalid = false;
        self.search_failed = false;
        self.view_filters = view
            .filter(|view| view.settings.is_none())
            .map_or_else(ViewFilters::default, |view| view.filters.clone());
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

    pub(super) fn filter_trigger(&self, blocked: bool, cx: &mut Context<Self>) -> AnyElement {
        self.canonical_table_settings_trigger(blocked, cx)
            .unwrap_or_else(|| {
                Button::new("board-filter")
                    .label("Filter")
                    .disabled(true)
                    .into_any_element()
            })
    }

    pub(super) fn open_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.view_actions_blocked(cx) {
            return;
        }
        if let Some(screen) = self.map_view.clone() {
            w.defer(cx, move |w, cx| {
                screen.update(cx, |screen, cx| {
                    screen.open_section(super::map::Section::Filters, w, cx)
                })
            });
        }
    }
    fn saved_views_model(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Entity<ViewsDialog> {
        if let Some(dialog) = &self.saved_views {
            return dialog.clone();
        }
        let owner = cx.weak_entity();
        let binding = self.binding.clone();
        let board = self.board;
        let writable = self.read.is_editable();
        let dialog = cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search views"));
            let events = cx.subscribe_in(&search, w, |s: &mut ViewsDialog, input, event, w, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = catalogue::bounded_input(&input.read(cx).value(), 200);
                    if text != input.read(cx).value().as_str() {
                        input.update(cx, |input, cx| input.set_value(text, w, cx));
                    }
                    s.scroll.set_offset(Default::default());
                    cx.notify();
                }
            });
            ViewsDialog::new(owner, binding, board, writable, search, events)
        });
        cx.observe(&dialog, |_, _, cx| cx.notify()).detach();
        self.saved_views = Some(dialog.clone());
        dialog
    }

    pub(crate) fn accept_view_catalog(
        &mut self,
        catalog: boardcraft_mobile_edit_client::ViewCatalog,
        active: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.saved_views_model(w, cx).update(cx, |dialog, cx| {
            dialog.active = Some(active);
            dialog.accept(catalog, cx);
        });
    }

    pub(super) fn load_saved_views(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.saved_views_model(w, cx)
            .update(cx, |dialog, cx| dialog.reload(w, cx));
    }

    pub(crate) fn canonical_main_view_id(&self, cx: &App) -> Option<Uuid> {
        self.saved_views.as_ref().and_then(|dialog| {
            dialog
                .read(cx)
                .views
                .iter()
                .find(|view| view.is_main)
                .map(|view| view.id)
        })
    }

    pub(crate) fn deleting_active_view(&self, cx: &App) -> bool {
        self.saved_views.as_ref().is_some_and(|dialog| {
            let dialog = dialog.read(cx);
            dialog.deleting.is_some() && dialog.deleting == dialog.active
        })
    }

    pub(super) fn open_main_table_destination(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.canonical_main_view_id(cx) {
            self.saved_views_model(w, cx)
                .update(cx, |dialog, cx| dialog.apply(id, w, cx));
        } else {
            cx.emit(OpenBoard(self.board));
        }
    }

    pub(crate) fn desktop_view_navigation(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self
            .map_view
            .as_ref()
            .map(|screen| screen.read(cx).view_id());
        let writable = self.read.is_editable();
        self.saved_views_model(w, cx).update(cx, |dialog, cx| {
            dialog.active = active.or(dialog.active);
            dialog.writable = writable;
            dialog.tabs(w, cx)
        })
    }

    pub(crate) fn native_view_catalogue(
        &mut self,
        safe_top: gpui_kit::Pixels,
        safe_bottom: gpui_kit::Pixels,
        palette: crate::home::Palette,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.presentation.is_touch() || !self.views_open {
            return None;
        }
        let dialog = self.saved_views.as_ref()?.clone();
        if !dialog.read(cx).sheet || dialog.read(cx).adding {
            return None;
        }
        let focus = self.views_focus.clone();
        Some(dialog.update(cx, |dialog, cx| {
            dialog.native_sheet(safe_top, safe_bottom, palette, focus, w, cx)
        }))
    }

    pub(crate) fn dismiss_views(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.views_open {
            return false;
        }
        if let Some(dialog) = self.saved_views.clone() {
            // Close after this Table update: the catalogue restores its owner's focus.
            w.defer(cx, move |w, cx| {
                dialog.update(cx, |dialog, cx| dialog.close_surface(w, cx))
            });
        }
        true
    }

    pub(crate) fn open_views(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_view_surface(false, w, cx);
    }

    fn open_view_surface(&mut self, adding: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.view_actions_blocked(cx) || self.read.is_name_only() {
            return;
        }
        if adding && !self.read.is_editable() {
            return;
        }
        self.views_focus.focus(w, cx);
        let dialog = self.saved_views_model(w, cx);
        self.views_open = true;
        let sheet = self.presentation.is_touch() && !adding;
        let active = self
            .map_view
            .as_ref()
            .map(|screen| screen.read(cx).view_id());
        dialog.update(cx, |dialog, cx| {
            dialog.sheet = sheet;
            dialog.adding = adding;
            dialog.active = active.or(dialog.active);
            dialog
                .search
                .update(cx, |input, cx| input.set_value("", w, cx));
            dialog.scroll.set_offset(Default::default());
            if sheet {
                dialog.reload(w, cx);
            }
            cx.notify();
        });
        let owner = cx.weak_entity();
        if !sheet {
            w.open_dialog(cx, move |shell, _, cx| {
                let owner = owner.clone();
                shell
                    .title(if adding { "Add view" } else { "Views" })
                    .overlay_closable(!dialog.read(cx).pending)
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

    pub(crate) fn add_view(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_view_surface(true, w, cx);
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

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
}
