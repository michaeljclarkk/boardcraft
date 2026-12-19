//! The scope, category and date controls used inside the shared search view.
use super::*;
use gpui_kit::component::{calendar::Date, slider::Slider};

const SCOPES: [Scope; 4] = [Scope::Workspace, Scope::Board, Scope::Person, Scope::Group];
const UPDATE_FILTERS: [(UpdateSearchFilter, &str); 7] = [
    (UpdateSearchFilter::IMentioned, "I was mentioned"),
    (UpdateSearchFilter::IWrote, "I wrote"),
    (UpdateSearchFilter::HasAttachments, "Has attachments"),
    (UpdateSearchFilter::HasLinks, "Has links"),
    (UpdateSearchFilter::IsReply, "Is a reply"),
    (UpdateSearchFilter::IDidNotReply, "Didn't reply"),
    (UpdateSearchFilter::Archived, "Archived"),
];
const FILE_FILTERS: [(SearchFileType, &str); 9] = [
    (SearchFileType::Image, "Images"),
    (SearchFileType::Word, "Word"),
    (SearchFileType::PowerPoint, "PowerPoint"),
    (SearchFileType::Excel, "Excel"),
    (SearchFileType::Pdf, "PDF"),
    (SearchFileType::Zip, "ZIP"),
    (SearchFileType::Music, "Music"),
    (SearchFileType::Video, "Video"),
    (SearchFileType::Plain, "Other"),
];

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Board => "Board",
            Self::Person => "Person",
            Self::Group => "Group",
        }
    }

    fn selected(self, criteria: &GlobalSearchInput) -> Vec<String> {
        match self {
            Self::Workspace => criteria.workspace_ids.iter().map(Uuid::to_string).collect(),
            Self::Board => criteria.board_ids.iter().map(Uuid::to_string).collect(),
            Self::Person => criteria.person_ids.clone(),
            Self::Group => criteria.group_ids.clone(),
        }
    }

    fn choices(self, home: &SearchHome) -> Vec<(String, String)> {
        if self == Self::Person {
            return home
                .people
                .iter()
                .map(|person| (person.id.clone(), person.name.clone()))
                .collect();
        }
        let choices = match self {
            Self::Workspace => &home.workspaces,
            Self::Board => &home.boards,
            Self::Group => &home.groups,
            Self::Person => unreachable!(),
        };
        choices
            .iter()
            .map(|choice| (choice.id.clone(), choice.name.clone()))
            .collect()
    }

    fn capped(self, home: &SearchHome) -> bool {
        match self {
            Self::Workspace => home.has_more_workspaces,
            Self::Board => home.has_more_boards,
            Self::Person => home.has_more_people,
            Self::Group => home.has_more_groups,
        }
    }

    fn toggle(self, id: String, criteria: &mut GlobalSearchInput) {
        match self {
            Self::Workspace => {
                if let Ok(id) = id.parse() {
                    toggle(&mut criteria.workspace_ids, id);
                }
            }
            Self::Board => {
                if let Ok(id) = id.parse() {
                    toggle(&mut criteria.board_ids, id);
                }
            }
            Self::Person => toggle(&mut criteria.person_ids, id),
            Self::Group => toggle(&mut criteria.group_ids, id),
        }
    }

    fn clear(self, criteria: &mut GlobalSearchInput) {
        match self {
            Self::Workspace => criteria.workspace_ids.clear(),
            Self::Board => criteria.board_ids.clear(),
            Self::Person => criteria.person_ids.clear(),
            Self::Group => criteria.group_ids.clear(),
        }
    }
}

impl GlobalSearch {
    pub(super) fn category_filters(&self, cx: &Context<Self>) -> impl IntoElement {
        let kind = self
            .criteria
            .types
            .first()
            .filter(|_| self.criteria.types.len() == 1);
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .gap_y_2()
            .py_2()
            .children((kind == Some(&SearchResultKind::Item)).then(|| {
                Checkbox::new("search-archived-items")
                    .label("Search archived items")
                    .checked(self.criteria.include_archived)
                    .on_click(cx.listener(|view, value, _, cx| {
                        view.criteria.include_archived = *value;
                        view.criteria_changed(cx);
                    }))
            }))
            .children((kind == Some(&SearchResultKind::Update)).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(UPDATE_FILTERS.map(|(filter, label)| {
                        Checkbox::new(SharedString::from(format!("filter-update-{filter:?}")))
                            .label(label)
                            .checked(self.criteria.post_filters.contains(&filter))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                toggle(&mut view.criteria.post_filters, filter);
                                view.criteria_changed(cx);
                            }))
                    }))
            }))
            .children((kind == Some(&SearchResultKind::File)).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(FILE_FILTERS.map(|(filter, label)| {
                        Checkbox::new(SharedString::from(format!("filter-file-{filter:?}")))
                            .label(label)
                            .checked(self.criteria.file_types.contains(&filter))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                toggle(&mut view.criteria.file_types, filter);
                                view.criteria_changed(cx);
                            }))
                    }))
            }))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("Sort by"),
                    )
                    .child(self.sort_button(cx)),
            )
    }

    fn sort_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        Button::new("search-sort")
            .outline()
            .small()
            .label(if self.criteria.sort == SearchSort::Time {
                "Time"
            } else {
                "Relevance"
            })
            .child(Icon::new(IconName::ChevronDown).with_size(px(14.)))
            .dropdown_menu(move |menu, _, _| {
                [
                    (SearchSort::Relevance, "Relevance"),
                    (SearchSort::Time, "Time"),
                ]
                .into_iter()
                .fold(menu, |menu, (sort, label)| {
                    let view = view.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        _ = view.update(cx, |view, cx| {
                            view.criteria.sort = sort;
                            view.criteria_changed(cx);
                        });
                    }))
                })
            })
    }

    pub(super) fn filter_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let quick = self.quick();
        let open = self.panel.is_some();
        let chip = |scope: Scope| {
            let selected = scope.selected(&self.criteria);
            let id = selected.first()?;
            let name = self
                .scope_name
                .as_ref()
                .filter(|(chosen, _)| chosen == id)
                .map(|(_, name)| name.clone())
                .or_else(|| {
                    self.home.as_ref().and_then(|home| {
                        scope
                            .choices(home)
                            .into_iter()
                            .find(|(choice, _)| choice == id)
                            .map(|(_, name)| name)
                    })
                })
                .unwrap_or_else(|| id.clone());
            let label = if quick {
                name
            } else {
                let more = if selected.len() > 1 {
                    format!(" +{}", selected.len() - 1)
                } else {
                    String::new()
                };
                format!("{}: {name}{more}", scope.name())
            };
            Some(
                div()
                    .flex()
                    .items_center()
                    .max_w(px(250.))
                    .bg(cx.theme().selection)
                    .rounded_md()
                    .child(
                        Button::new(SharedString::from(format!(
                            "selected-search-{}",
                            scope.name()
                        )))
                        .ghost()
                        .small()
                        .min_w_0()
                        .child(div().truncate().child(label))
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.show_filter(Some(FilterPanel::Scope(scope)), window, cx)
                            },
                        )),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "remove-search-{}",
                            scope.name()
                        )))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label(format!(
                            "Remove {} filter",
                            scope.name().to_lowercase()
                        ))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            scope.clear(&mut view.criteria);
                            view.criteria_changed(cx);
                        })),
                    ),
            )
        };
        let relation = RELATIONS
            .iter()
            .find(|(relation, _, _)| *relation == self.criteria.relation);
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .py_2()
            .when(quick, |row| row.px_6())
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("FILTERS"),
            )
            .child(
                div()
                    .id("search-filter-anchor")
                    .relative()
                    .child(
                        Button::new("add-global-search-filter")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .label("Add filter")
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let panel = (!open).then_some(FilterPanel::Menu);
                                view.show_filter(panel, window, cx);
                            })),
                    )
                    .children(self.panel.map(|panel| {
                        gpui_kit::deferred(
                            div()
                                .id("global-search-filter-popover")
                                .absolute()
                                .top_full()
                                .left_0()
                                .w(px(260.))
                                .occlude()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().popover)
                                .rounded_md()
                                .shadow_md()
                                .p_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .role(Role::Dialog)
                                .aria_label("Search filters")
                                .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                                    if view.panel == Some(FilterPanel::Date) {
                                        view.cancel_dates(window, cx);
                                    } else if view.panel.take().is_some() {
                                        view.scope_request = None;
                                        cx.notify();
                                    }
                                }))
                                .child(match panel {
                                    FilterPanel::Menu => self.filter_menu(cx).into_any_element(),
                                    FilterPanel::Scope(scope) => {
                                        self.scope_picker(scope, cx).into_any_element()
                                    }
                                    FilterPanel::Date => self.date_picker(cx).into_any_element(),
                                }),
                        )
                        .with_priority(3)
                    })),
            )
            .children(
                SCOPES
                    .into_iter()
                    .filter(|scope| !quick || *scope == Scope::Workspace)
                    .filter_map(chip),
            )
            .children(relation.map(|(_, label, _)| {
                div()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .px_1()
                    .bg(cx.theme().selection)
                    .child(*label)
                    .child(
                        Button::new("remove-search-relation")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .accessibility_label("Remove related to me filter")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.criteria.relation = SearchRelation::Any;
                                view.criteria_changed(cx);
                            })),
                    )
            }))
            .children((quick && self.criteria.include_archived).then(|| {
                div()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .px_1()
                    .bg(cx.theme().selection)
                    .child("Include archived")
                    .child(
                        Button::new("remove-quick-archived")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .accessibility_label("Remove include archived filter")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.criteria.include_archived = false;
                                view.criteria_changed(cx);
                            })),
                    )
            }))
            .children((!quick).then(|| {
                Button::new("share-global-search")
                    .outline()
                    .small()
                    .label("Share")
                    .accessibility_label("Share search")
                    .on_click(cx.listener(|view, _, window, cx| {
                        let title = if view.criteria.query.is_empty() {
                            "Search Everything".to_string()
                        } else {
                            view.criteria.query.clone()
                        };
                        crate::item::ShareLink::search(
                            view.session.clone(),
                            title,
                            view.services.search_link(&view.criteria),
                            window,
                            cx,
                        );
                    }))
            }))
            .children(has_filters(&self.criteria).then(|| {
                Button::new("clear-global-search-filters")
                    .ghost()
                    .small()
                    .label("Clear filters")
                    .on_click(cx.listener(|view, _, window, cx| {
                        let query = view.criteria.query.clone();
                        let types = if view.quick() || query.is_empty() {
                            Vec::new()
                        } else {
                            vec![SearchResultKind::Item]
                        };
                        view.apply(
                            GlobalSearchInput {
                                query,
                                types,
                                mode: view.mode(),
                                ..Default::default()
                            },
                            window,
                            cx,
                        );
                    }))
            }))
    }

    fn filter_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let quick = self.quick();
        div()
            .flex()
            .flex_col()
            .children((!quick).then(|| {
                div()
                    .px_2()
                    .py_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Add filter")
            }))
            .children(
                SCOPES
                    .into_iter()
                    .filter(|scope| {
                        !quick
                            || (*scope == Scope::Workspace
                                && self.criteria.workspace_ids.is_empty())
                    })
                    .map(|scope| {
                        Button::new(SharedString::from(format!(
                            "choose-search-{}",
                            scope.name()
                        )))
                        .ghost()
                        .justify_start()
                        .label(scope.name())
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.show_filter(Some(FilterPanel::Scope(scope)), window, cx)
                            },
                        ))
                    }),
            )
            .children((!quick).then(|| {
                Button::new("choose-search-date")
                    .ghost()
                    .justify_start()
                    .label("Date")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.show_filter(Some(FilterPanel::Date), window, cx)
                    }))
            }))
            .children(
                RELATIONS
                    .into_iter()
                    .filter(|_| !quick)
                    .map(|(relation, label, _)| {
                        Button::new(SharedString::from(format!("choose-search-{relation:?}")))
                            .ghost()
                            .justify_start()
                            .label(label)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.criteria.relation = relation;
                                view.show_filter(None, window, cx);
                                view.criteria_changed(cx);
                            }))
                    }),
            )
            .children((quick && !self.criteria.include_archived).then(|| {
                Button::new("quick-search-include-archived")
                    .ghost()
                    .justify_start()
                    .label("Include archived")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.criteria.include_archived = true;
                        view.show_filter(None, window, cx);
                        view.criteria_changed(cx);
                    }))
            }))
            .children(
                (quick
                    && self.criteria.include_archived
                    && !self.criteria.workspace_ids.is_empty())
                .then(|| {
                    div()
                        .p_2()
                        .text_color(cx.theme().muted_foreground)
                        .child("All filters are in use.")
                }),
            )
    }

    fn show_filter(
        &mut self,
        panel: Option<FilterPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel = panel;
        self.more_open = false;
        self.scope_page = None;
        self.scope_request = None;
        self.scope_error = false;
        self.scope_index = 0;
        match panel {
            Some(FilterPanel::Scope(scope)) => {
                let placeholder = if self.quick() {
                    "Search workspaces"
                } else {
                    "Search"
                };
                self.filter_query.update(cx, |input, cx| {
                    input.set_placeholder(placeholder, window, cx);
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
                if self.quick() && scope == Scope::Workspace {
                    self.load_scope(cx);
                }
            }
            Some(FilterPanel::Date) => {
                self.from.update(cx, |input, cx| input.focus(window, cx));
            }
            None => self.focus_query(window, cx),
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn load_scope(&mut self, cx: &mut Context<Self>) {
        if !self.quick() || self.panel != Some(FilterPanel::Scope(Scope::Workspace)) {
            return;
        }
        self.scope_request = None;
        self.scope_error = false;
        self.scope_page = None;
        let query = self.filter_query.read(cx).value().to_string();
        let services = self.services.clone();
        self.scope_request = Some(cx.spawn(async move |view, cx| {
            if !query.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            let result = services.search_workspace_choices(query.clone(), 0).await;
            _ = view.update(cx, |view, cx| {
                if view.panel != Some(FilterPanel::Scope(Scope::Workspace))
                    || view.filter_query.read(cx).value().as_ref() != query
                {
                    return;
                }
                view.scope_request = None;
                match result {
                    Ok(page) => view.scope_page = Some(page),
                    Err(EditError::SessionRejected) => cx.emit(GlobalSearchEvent::SessionRejected),
                    Err(_) => view.scope_error = true,
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn visible_scope_choices(&self, scope: Scope, cx: &App) -> Vec<(String, String)> {
        let query = self.filter_query.read(cx).value().to_lowercase();
        if !self.quick() {
            return self.home.as_ref().map_or_else(Vec::new, |home| {
                scope
                    .choices(home)
                    .into_iter()
                    .filter(|(_, name)| name.to_lowercase().contains(&query))
                    .collect()
            });
        }
        let choices = || {
            self.scope_page
                .iter()
                .flat_map(|page| &page.choices)
                .map(|SearchScopeChoice { id, name, .. }| (id.clone(), name.clone()))
        };
        if query.is_empty() {
            let recent = self
                .home
                .iter()
                .flat_map(|home| &home.recently_visited)
                .filter(|result| result.kind == SearchResultKind::Workspace)
                .filter_map(|result| {
                    result
                        .workspace_id
                        .map(|id| (id.to_string(), result.title.clone()))
                })
                .take(5)
                .collect::<Vec<_>>();
            return if recent.is_empty() {
                choices().take(5).collect()
            } else {
                recent
            };
        }
        let mut remote = choices().collect::<Vec<_>>();
        if let Some(home) = &self.home {
            let matches = Scope::Workspace
                .choices(home)
                .into_iter()
                .filter(|(id, name)| {
                    !remote.iter().any(|(remote_id, _)| remote_id == id)
                        && name.to_lowercase().contains(&query)
                })
                .take(20usize.saturating_sub(remote.len()))
                .collect::<Vec<_>>();
            remote.extend(matches);
        }
        remote
    }

    pub(super) fn scope_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let choices = self.visible_scope_choices(Scope::Workspace, cx);
        match key {
            "up" => self.scope_index = self.scope_index.saturating_sub(1),
            "down" => {
                self.scope_index = (self.scope_index + 1).min(choices.len().saturating_sub(1))
            }
            "enter" => {
                if let Some((id, name)) = choices.get(self.scope_index) {
                    self.select_scope(Scope::Workspace, id.clone(), name.clone(), window, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn select_scope(
        &mut self,
        scope: Scope,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quick() {
            if let Ok(workspace) = id.parse() {
                self.criteria.workspace_ids = vec![workspace];
                self.scope_name = Some((id, name));
                self.show_filter(None, window, cx);
            }
        } else {
            scope.toggle(id, &mut self.criteria);
        }
        self.criteria_changed(cx);
    }

    fn scope_picker(&self, scope: Scope, cx: &Context<Self>) -> impl IntoElement {
        let quick = self.quick();
        let choices = self.visible_scope_choices(scope, cx);
        let empty = choices.is_empty();
        let selected = scope.selected(&self.criteria);
        div().flex().flex_col().gap_2()
            .children((!quick).then(|| {
                div().flex().items_center().justify_between().px_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(scope.name()))
                    .child(Button::new("all-global-search-filters").ghost().small().label("All filters")
                        .on_click(cx.listener(|view, _, window, cx| view.show_filter(Some(FilterPanel::Menu), window, cx))))
            }))
            .child(Input::new(&self.filter_query).small().w_full().id("global-search-filter-query")
                .aria_label(if quick { "Search workspaces".to_owned() } else { format!("Find {}", scope.name().to_lowercase()) }))
            .child(
                div().id("global-search-scope-choices").overflow_y_scroll().max_h(px(210.)).flex().flex_col().gap_1()
                    .children(choices.into_iter().enumerate().map(|(index, (id, name))| {
                        let element = SharedString::from(format!("search-scope-{}-{id}", scope.name()));
                        let checked = selected.contains(&id);
                        let label = name.clone();
                        if quick {
                            Button::new(element).ghost().small().justify_start().w_full()
                                .selected(index == self.scope_index).label(label)
                                .on_click(cx.listener(move |view, _, window, cx| view.select_scope(scope, id.clone(), name.clone(), window, cx)))
                                .into_any_element()
                        } else {
                            Checkbox::new(element).label(label).checked(checked)
                                .on_click(cx.listener(move |view, _, window, cx| view.select_scope(scope, id.clone(), name.clone(), window, cx)))
                                .into_any_element()
                        }
                    })),
            )
            .children(self.scope_error.then(|| self.problem(
                "retry-search-workspaces",
                "Workspaces could not be loaded.".into(),
                cx.listener(|view, _, _, cx| view.load_scope(cx)),
                cx,
            )))
            .children((empty && !self.scope_error).then(|| {
                let label = if quick {
                    if self.scope_request.is_some() { "Loading workspaces…" } else { "No matching workspaces" }
                } else if self.home.is_some() { "No matches" } else { "Loading choices…" };
                div().text_color(cx.theme().muted_foreground).child(label)
            }))
            .children((quick && self.scope_page.as_ref().is_some_and(|page| page.has_more)
                && !self.filter_query.read(cx).value().is_empty()).then(|| {
                div().text_xs().text_color(cx.theme().muted_foreground).child("Refine your search to find more workspaces.")
            }))
            .children((!quick && self.home.as_ref().is_some_and(|home| scope.capped(home))).then(|| {
                div().text_xs().text_color(cx.theme().muted_foreground)
                    .child("This list shows the first available choices. Search results still include the whole selected scope.")
            }))
            .children((!quick).then(|| {
                Button::new("finish-global-search-filter").primary().small().label("Done")
                    .on_click(cx.listener(|view, _, window, cx| view.show_filter(None, window, cx)))
            }))
    }

    pub(super) fn date_active(&self) -> bool {
        self.criteria.date_from.is_some() || self.criteria.date_to.is_some()
    }

    pub(super) fn date_toggle(&self, cx: &Context<Self>) -> Button {
        Button::new("global-search-date-toggle")
            .outline()
            .small()
            .selected(self.date_active())
            .label(if self.date_active() {
                format!(
                    "{} – {}",
                    self.criteria.date_from.as_deref().unwrap_or("Any date"),
                    self.criteria.date_to.as_deref().unwrap_or("Today")
                )
            } else {
                "Filter by date".to_owned()
            })
            .on_click(cx.listener(|view, _, window, cx| {
                if view.date_active() {
                    view.clear_dates(window, cx);
                } else {
                    let today = today();
                    let mut criteria = view.criteria.clone();
                    criteria.date_from = Some(date_text(today));
                    criteria.date_to = Some(date_text(today + 7));
                    if criteria.types.is_empty() {
                        criteria.types.push(SearchResultKind::Item);
                    }
                    view.apply(criteria, window, cx);
                }
            }))
    }

    fn clear_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(
            GlobalSearchInput {
                date_from: None,
                date_to: None,
                ..self.criteria.clone()
            },
            window,
            cx,
        );
    }

    fn date_values(&self, cx: &App) -> Option<(Option<String>, Option<String>)> {
        let from = self.from.read(cx).value().to_string();
        let to = self.to.read(cx).value().to_string();
        if (!from.is_empty() && date_day(&from).is_none())
            || (!to.is_empty() && date_day(&to).is_none())
            || (!from.is_empty() && !to.is_empty() && from > to)
        {
            return None;
        }
        Some((
            (!from.is_empty()).then_some(from),
            (!to.is_empty()).then_some(to),
        ))
    }

    pub(super) fn date_changed(
        &mut self,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::PressEnter { .. }) && self.panel == Some(FilterPanel::Date) {
            self.apply_dates(window, cx);
        } else if matches!(event, InputEvent::Change) {
            if self.panel != Some(FilterPanel::Date) {
                self.update_dates(window, cx);
            }
            cx.notify();
        }
    }

    fn apply_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.date_values(cx).is_some() {
            self.update_dates(window, cx);
            self.show_filter(None, window, cx);
        }
    }

    fn update_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.date_values(cx) {
            if from != self.criteria.date_from || to != self.criteria.date_to {
                self.criteria.date_from = from;
                self.criteria.date_to = to;
                self.sync_slider(window, cx);
                self.criteria_changed(cx);
            }
        }
    }

    fn date_field(&self, from: bool) -> impl IntoElement {
        let (id, label, state) = if from {
            ("global-search-date-from", "From", &self.from)
        } else {
            ("global-search-date-to", "To", &self.to)
        };
        div().flex().items_center().gap_2().child(label).child(
            Input::new(state)
                .id(id)
                .small()
                .w(px(132.))
                .aria_label(label),
        )
    }

    fn date_picker(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Filter by date"),
            )
            .child(self.date_field(true))
            .child(self.date_field(false))
            .children(
                self.date_values(cx)
                    .is_none()
                    .then(|| self.date_validation(cx)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-search-dates")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(
                                cx.listener(|view, _, window, cx| view.cancel_dates(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("apply-search-dates")
                            .primary()
                            .small()
                            .label("Apply")
                            .disabled(self.date_values(cx).is_none())
                            .on_click(
                                cx.listener(|view, _, window, cx| view.apply_dates(window, cx)),
                            ),
                    ),
            )
    }

    pub(super) fn cancel_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_filter(None, window, cx);
        for (input, value) in [
            (&self.from, &self.criteria.date_from),
            (&self.to, &self.criteria.date_to),
        ] {
            input.update(cx, |state, cx| {
                state.set_value(value.as_deref().unwrap_or_default(), window, cx)
            });
        }
    }

    fn date_validation(&self, cx: &Context<Self>) -> impl IntoElement {
        let from = self.from.read(cx).value().to_string();
        let to = self.to.read(cx).value().to_string();
        let text = if date_day(&from).is_some() && date_day(&to).is_some() {
            "Choose an end date on or after the start date."
        } else {
            "Enter a valid date in YYYY-MM-DD format."
        };
        div()
            .id("global-search-date-validation")
            .role(Role::Alert)
            .text_xs()
            .text_color(cx.theme().danger)
            .child(text)
    }

    fn slider_window(&self) -> (i64, i64, i64, i64) {
        let today = today();
        let from = self
            .criteria
            .date_from
            .as_deref()
            .and_then(date_day)
            .unwrap_or(today);
        let to = self
            .criteria
            .date_to
            .as_deref()
            .and_then(date_day)
            .unwrap_or(from + 7);
        let Date::Single(Some(date)) = Date::Single(date_text(today).parse().ok()) else {
            unreachable!()
        };
        let month = i64::from(date.year()) * 12 + i64::from(date.month()) - 1;
        let month_start = |month: i64| {
            date_day(&format!(
                "{:04}-{:02}-01",
                month.div_euclid(12),
                month.rem_euclid(12) + 1
            ))
            .unwrap_or(today)
        };
        let min = month_start(month - i64::from(self.date_months))
            .min(from)
            .min(to);
        let max = month_start(month + i64::from(self.date_months))
            .max(from)
            .max(to);
        (min, max, from, to)
    }

    pub(super) fn sync_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.date_active() {
            return;
        }
        let (min, max, from, to) = self.slider_window();
        let point = |value| (value - min) as f32 / (max - min) as f32 * 10_000.;
        self.date_slider.update(cx, |slider, cx| {
            slider.set_value((point(from), point(to)), window, cx)
        });
    }

    pub(super) fn slide_dates(
        &mut self,
        from: f32,
        to: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (min, max, _, _) = self.slider_window();
        let date =
            |value: f32| date_text(min + ((max - min) as f32 * value / 10_000.).round() as i64);
        self.apply(
            GlobalSearchInput {
                date_from: Some(date(from)),
                date_to: Some(date(to)),
                ..self.criteria.clone()
            },
            window,
            cx,
        );
    }

    pub(super) fn date_range(&self, cx: &Context<Self>) -> impl IntoElement {
        let (min, max, _, _) = self.slider_window();
        let ticks = if self.date_months >= 16 {
            5
        } else {
            self.date_months + 1
        };
        let today_offset = (today() - min) as f32 / (max - min) as f32;
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .py_3()
            .children((self.panel != Some(FilterPanel::Date)).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.date_field(true))
                    .child(self.date_field(false))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("search-date-zoom-out")
                                    .outline()
                                    .small()
                                    .label("−")
                                    .accessibility_label("Zoom out date range")
                                    .disabled(self.date_months >= 32)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.date_months *= 2;
                                        view.sync_slider(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(format!("{} months", self.date_months * 2))
                            .child(
                                Button::new("search-date-zoom-in")
                                    .outline()
                                    .small()
                                    .label("+")
                                    .accessibility_label("Zoom in date range")
                                    .disabled(self.date_months <= 2)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.date_months /= 2;
                                        view.sync_slider(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Button::new("remove-search-date")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .accessibility_label("Remove date filter")
                            .on_click(
                                cx.listener(|view, _, window, cx| view.clear_dates(window, cx)),
                            ),
                    )
            }))
            .children(
                self.date_values(cx)
                    .is_none()
                    .then(|| self.date_validation(cx)),
            )
            .child(
                Slider::new(&self.date_slider)
                    .w_full()
                    .accessibility_label("Search date range"),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .children((0..ticks).map(|index| {
                        let day = min + (max - min) * i64::from(index) / i64::from(ticks - 1);
                        let date = date_text(day);
                        let style = crate::groups::date_caption(
                            &date,
                            self.date_months >= 16,
                            boardcraft_client::UserDateFormat::DayFirst,
                        );
                        div().child(style)
                    })),
            )
            .child(
                div()
                    .relative()
                    .h_4()
                    .text_xs()
                    .text_color(cx.theme().link)
                    .child(
                        div()
                            .absolute()
                            .left(gpui_kit::relative(today_offset))
                            .child("Today"),
                    ),
            )
    }
}

fn today() -> i64 {
    let elapsed = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .unwrap_or_default();
    (elapsed.as_secs() as i64 + 10 * 3_600).div_euclid(86_400)
}

fn date_day(value: &str) -> Option<i64> {
    if value.len() != 10 {
        return None;
    }
    let Date::Single(Some(date)) = Date::Single(value.parse().ok()) else {
        return None;
    };
    let year = i64::from(date.year()) - i64::from(date.month() <= 2);
    let month = i64::from(date.month());
    let era = year.div_euclid(400);
    let year_in_era = year - era * 400;
    let march_month = if month > 2 { month - 3 } else { month + 9 };
    let ordinal = (153 * march_month + 2) / 5 + i64::from(date.day()) - 1;
    Some(
        era * 146_097 + year_in_era * 365 + year_in_era / 4 - year_in_era / 100 + ordinal - 719_468,
    )
}

fn date_text(day: i64) -> String {
    let day = day + 719_468;
    let era = day.div_euclid(146_097);
    let era_day = day - era * 146_097;
    let year_in_era = (era_day - era_day / 1460 + era_day / 36_524 - era_day / 146_096) / 365;
    let year = year_in_era + era * 400;
    let ordinal = era_day - (365 * year_in_era + year_in_era / 4 - year_in_era / 100);
    let march_month = (5 * ordinal + 2) / 153;
    let month = if march_month < 10 {
        march_month + 3
    } else {
        march_month - 9
    };
    let day = ordinal - (153 * march_month + 2) / 5 + 1;
    format!("{:04}-{month:02}-{day:02}", year + i64::from(month <= 2))
}
