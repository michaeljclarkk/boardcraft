//! The application's Search Everything and desktop Quick Search share one search state.
use std::{rc::Rc, time::Duration};

use boardcraft_client::{
    EditError, GlobalSearchInput, GlobalSearchPage, GlobalSearchResult, SearchFileType, SearchHome,
    SearchMode, SearchRelation, SearchResultKind, SearchScopeChoice, SearchScopeChoicePage,
    SearchSort, UpdateSearchFilter,
};
use gpui_kit::base::{FocusTrapElement, Selectable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render,
    Role, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    Window,
    assets::IconName,
    component::{
        ActiveTheme, Colorize, Disableable, Icon, Sizable, VirtualListScrollHandle,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        slider::{SliderEvent, SliderState, SliderValue},
        spinner::Spinner,
        switch::Switch,
    },
    div, px,
};
use uuid::Uuid;

use crate::{
    session::Session,
    workspace::{WorkspaceFuture, WorkspaceTransport},
};

mod filters;
mod results;

const CLASSIC_TABS: [(&str, Option<SearchResultKind>); 7] = [
    ("All", None),
    ("Cross Boards", Some(SearchResultKind::Item)),
    ("Updates", Some(SearchResultKind::Update)),
    ("Files", Some(SearchResultKind::File)),
    ("People", Some(SearchResultKind::Person)),
    ("Tags", Some(SearchResultKind::Tag)),
    ("Docs", Some(SearchResultKind::Document)),
];
const QUICK_TYPES: [SearchResultKind; 4] = [
    SearchResultKind::Board,
    SearchResultKind::Item,
    SearchResultKind::Document,
    SearchResultKind::Agent,
];
const RELATIONS: [(SearchRelation, &str, IconName); 4] = [
    (
        SearchRelation::AssignedToMe,
        "I'm assigned to",
        IconName::PanelsTopLeft,
    ),
    (SearchRelation::MyFiles, "My Files", IconName::File),
    (
        SearchRelation::ArchivedBoards,
        "Archived Boards",
        IconName::Archive,
    ),
    (
        SearchRelation::MentionedMe,
        "I was mentioned",
        IconName::AtSign,
    ),
];

#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "Search events are dispatched one at a time and consumed immediately by the screen"
)]
pub(crate) enum GlobalSearchEvent {
    Close,
    Export(GlobalSearchInput),
    Open(GlobalSearchResult),
    SessionRejected,
    MobileCommand(MobileSearchCommand),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum MobileSearchCommand {
    Home,
    Workspaces,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Workspace,
    Board,
    Person,
    Group,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterPanel {
    Menu,
    Scope(Scope),
    Date,
}

pub(crate) struct GlobalSearch {
    session: Session,
    services: Rc<dyn WorkspaceTransport>,
    active: bool,
    touch: bool,
    top_inset: Pixels,
    bottom_inset: Pixels,
    criteria: GlobalSearchInput,
    query: Entity<InputState>,
    filter_query: Entity<InputState>,
    from: Entity<InputState>,
    to: Entity<InputState>,
    date_slider: Entity<SliderState>,
    _events: Vec<Subscription>,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    home: Option<SearchHome>,
    home_request: Option<Task<()>>,
    home_error: Option<SharedString>,
    page: Option<GlobalSearchPage>,
    search_request: Option<Task<()>>,
    search_generation: u64,
    search_error: Option<SharedString>,
    action_request: Option<Task<()>>,
    action_error: Option<SharedString>,
    saving: bool,
    export_generation: u64,
    exporting: bool,
    export_status: Option<SharedString>,
    preference_busy: bool,
    scroll: ScrollHandle,
    quick_scroll: VirtualListScrollHandle,
    result_scroll: VirtualListScrollHandle,
    thread_scroll: ScrollHandle,
    active_result: usize,
    reveal_active: std::cell::Cell<bool>,
    panel: Option<FilterPanel>,
    more_open: bool,
    scope_page: Option<SearchScopeChoicePage>,
    scope_request: Option<Task<()>>,
    scope_error: bool,
    scope_index: usize,
    scope_name: Option<(String, String)>,
    suggestions: Vec<String>,
    suggestions_request: Option<Task<()>>,
    suggestions_open: bool,
    suggestion_index: usize,
    preview: Option<GlobalSearchResult>,
    attachment_origin: Option<GlobalSearchResult>,
    preview_focus: FocusHandle,
    preview_return: Option<FocusHandle>,
    related_link: Option<Entity<crate::item::ShareLink>>,
    linked_update: Option<Result<boardcraft_client::LinkedUpdate, SharedString>>,
    file_preview: Option<results::FilePreview>,
    file_request: Option<Task<()>>,
    date_months: u32,
    personal: boardcraft_client::UserPresentation,
}

impl EventEmitter<GlobalSearchEvent> for GlobalSearch {}

impl GlobalSearch {
    pub(crate) fn new(
        session: Session,
        services: Rc<dyn WorkspaceTransport>,
        touch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search Everything ...")
                .input_action(gpui_kit::TextInputAction::Search)
                .validate(|value, _| {
                    value.encode_utf16().count() <= 240 && !value.chars().any(char::is_control)
                })
        });
        let filter_query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let from = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let to = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let date_slider = cx.new(|_| SliderState::new().max(10_000.).default_value((0., 0.)));
        let events = vec![
            cx.subscribe_in(&query, window, |view, _, event, window, cx| {
                if !view.active {
                    return;
                }
                match event {
                    InputEvent::Change => view.query_changed(cx),
                    InputEvent::Blur => view.remember(cx),
                    InputEvent::PressEnter { .. } => view.enter(window, cx),
                    _ => {}
                }
            }),
            cx.subscribe(&filter_query, |view, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    view.scope_index = 0;
                    view.load_scope(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&from, window, |view, _, event, window, cx| {
                view.date_changed(event, window, cx);
            }),
            cx.subscribe_in(&to, window, |view, _, event, window, cx| {
                view.date_changed(event, window, cx);
            }),
            cx.subscribe_in(&date_slider, window, |view, _, event, window, cx| {
                if let SliderEvent::Change(SliderValue::Range(from, to)) = event {
                    view.slide_dates(*from, *to, window, cx);
                }
            }),
        ];
        let scroll = ScrollHandle::new();
        Self {
            session,
            services,
            active: false,
            touch,
            top_inset: px(0.),
            bottom_inset: px(0.),
            criteria: GlobalSearchInput::default(),
            query,
            filter_query,
            from,
            to,
            date_slider,
            _events: events,
            focus: cx.focus_handle(),
            previous_focus: None,
            home: None,
            home_request: None,
            home_error: None,
            page: None,
            search_request: None,
            search_generation: 0,
            search_error: None,
            action_request: None,
            action_error: None,
            saving: false,
            export_generation: 0,
            exporting: false,
            export_status: None,
            preference_busy: false,
            quick_scroll: VirtualListScrollHandle::from(scroll.clone()),
            result_scroll: VirtualListScrollHandle::from(scroll.clone()),
            scroll,
            thread_scroll: ScrollHandle::new(),
            active_result: 0,
            reveal_active: std::cell::Cell::new(false),
            panel: None,
            more_open: false,
            scope_page: None,
            scope_request: None,
            scope_error: false,
            scope_index: 0,
            scope_name: None,
            suggestions: Vec::new(),
            suggestions_request: None,
            suggestions_open: false,
            suggestion_index: 0,
            preview: None,
            attachment_origin: None,
            preview_focus: cx.focus_handle(),
            preview_return: None,
            related_link: None,
            linked_update: None,
            file_preview: None,
            file_request: None,
            date_months: 4,
            personal: boardcraft_client::UserPresentation::default(),
        }
    }

    pub(crate) fn set_insets(&mut self, top: Pixels, bottom: Pixels, cx: &mut Context<Self>) {
        self.top_inset = top;
        self.bottom_inset = bottom;
        cx.notify();
    }

    pub(crate) fn mode(&self) -> SearchMode {
        self.criteria.mode
    }

    pub(crate) fn set_user_presentation(
        &mut self,
        presentation: boardcraft_client::UserPresentation,
    ) {
        self.personal = presentation;
    }

    pub(crate) fn destination_error(&mut self, message: &str, cx: &mut Context<Self>) {
        self.action_error = Some(message.to_owned().into());
        cx.notify();
    }

    pub(crate) fn toolbar_mode(&self) -> SearchMode {
        if self
            .home
            .as_ref()
            .is_some_and(|home| home.use_quick_search_for_toolbar)
        {
            SearchMode::Quick
        } else {
            SearchMode::Classic
        }
    }

    pub(crate) fn prepare_toolbar(&mut self, cx: &mut Context<Self>) {
        if !self.touch {
            self.load_home(cx);
        }
    }

    pub(crate) fn open(
        &mut self,
        mode: SearchMode,
        mobile_query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let criteria = if let Some(query) = mobile_query {
            GlobalSearchInput {
                query,
                ..Default::default()
            }
        } else if mode == SearchMode::Quick {
            GlobalSearchInput::default()
        } else {
            self.criteria.clone()
        };
        self.open_criteria(GlobalSearchInput { mode, ..criteria }, window, cx);
    }

    pub(crate) fn open_criteria(
        &mut self,
        input: GlobalSearchInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.active {
            self.previous_focus = window.focused(cx);
        }
        self.active = true;
        self.preview = None;
        self.attachment_origin = None;
        self.related_link = None;
        self.file_request = None;
        self.linked_update = None;
        self.file_preview = None;
        self.panel = None;
        self.more_open = false;
        self.date_months = 4;
        self.apply(input, window, cx);
        self.load_home(cx);
        self.focus_query(window, cx);
    }

    pub(crate) fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.previous_focus = window.focused(cx);
        self.active = true;
        self.preview = None;
        self.attachment_origin = None;
        self.panel = None;
        self.more_open = false;
        self.load(false, false, cx);
        self.load_home(cx);
        self.focus_query(window, cx);
    }

    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember(cx);
        self.exporting = false;
        self.export_status = None;
        self.active = false;
        self.preview = None;
        self.attachment_origin = None;
        self.linked_update = None;
        self.preview_return = None;
        self.related_link = None;
        self.search_generation += 1;
        self.search_request = None;
        self.scope_request = None;
        self.suggestions_request = None;
        self.file_request = None;
        self.file_preview = None;
        if let Some(focus) = self.previous_focus.take() {
            focus.focus(window, cx);
        } else {
            window.blur(cx);
        }
        cx.notify();
    }

    pub(crate) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panel == Some(FilterPanel::Date) {
            self.cancel_dates(window, cx);
            return true;
        }
        if self.preview.take().is_some() {
            self.related_link = None;
            self.file_request = None;
            self.file_preview = None;
            if let Some(update) = self.attachment_origin.take() {
                self.preview = Some(update);
                self.preview_focus.focus(window, cx);
                cx.notify();
                return true;
            }
            self.linked_update = None;
            if let Some(focus) = self.preview_return.take() {
                focus.focus(window, cx);
            } else {
                self.focus_query(window, cx);
            }
            cx.notify();
            return true;
        }
        if self.panel.take().is_some()
            || std::mem::take(&mut self.suggestions_open)
            || std::mem::take(&mut self.more_open)
        {
            self.focus_query(window, cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    fn quick(&self) -> bool {
        self.mode() == SearchMode::Quick
    }

    fn searching(&self) -> bool {
        !self.criteria.query.trim().is_empty() || (!self.quick() && has_filters(&self.criteria))
    }

    fn focus_query(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |query, cx| query.focus(window, cx));
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let value = self.query.read(cx).value().to_string();
        if self.criteria.query == value {
            return;
        }
        self.criteria.query = value;
        if !self.quick() && self.criteria.types.is_empty() && !self.criteria.query.is_empty() {
            self.criteria.types.push(SearchResultKind::Item);
        }
        self.criteria_changed(cx);
    }

    fn criteria_changed(&mut self, cx: &mut Context<Self>) {
        self.exporting = false;
        self.export_status = None;
        self.action_error = None;
        self.suggestions_open = false;
        self.suggestion_index = 0;
        self.active_result = 0;
        self.reveal_active.set(false);
        self.scroll.set_offset(Default::default());
        self.load(false, true, cx);
        self.load_suggestions(cx);
    }

    pub(crate) fn refresh_results(&mut self, clear_preview: bool, cx: &mut Context<Self>) {
        self.home_request = None;
        if clear_preview {
            self.preview = None;
            self.attachment_origin = None;
            self.preview_return = None;
            self.related_link = None;
            self.linked_update = None;
            self.file_request = None;
            self.file_preview = None;
            self.scope_request = None;
            self.scope_page = None;
            self.scope_name = None;
            self.panel = None;
            self.home = None;
            self.page = None;
            self.suggestions.clear();
            self.suggestions_open = false;
            self.exporting = false;
            self.export_status = None;
        }
        if self.active {
            self.load_home(cx);
            self.load(false, false, cx);
            self.load_suggestions(cx);
        }
        cx.notify();
    }

    fn apply(
        &mut self,
        mut criteria: GlobalSearchInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        criteria.offset = 0;
        criteria.limit = if criteria.mode == SearchMode::Quick {
            20
        } else {
            30
        };
        self.criteria = criteria;
        let query = &self.criteria.query;
        self.query.update(cx, |state, cx| {
            state.set_placeholder(
                if self.criteria.mode == SearchMode::Quick {
                    "Search for anything"
                } else {
                    "Search Everything ..."
                },
                window,
                cx,
            );
            if state.value().as_ref() != query {
                state.set_value(query.clone(), window, cx);
            }
        });
        for (entity, value) in [
            (&self.from, &self.criteria.date_from),
            (&self.to, &self.criteria.date_to),
        ] {
            entity.update(cx, |input, cx| {
                let value = value.as_deref().unwrap_or_default();
                if input.value().as_ref() != value {
                    input.set_value(value, window, cx);
                }
            });
        }
        self.sync_slider(window, cx);
        self.criteria_changed(cx);
    }

    fn switch_mode(&mut self, mode: SearchMode, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.criteria.query.clone();
        let types = if mode == SearchMode::Classic && !query.is_empty() {
            vec![SearchResultKind::Item]
        } else {
            Vec::new()
        };
        self.panel = None;
        self.more_open = false;
        self.apply(
            GlobalSearchInput {
                query,
                mode,
                types,
                ..Default::default()
            },
            window,
            cx,
        );
        self.focus_query(window, cx);
    }

    fn load_home(&mut self, cx: &mut Context<Self>) {
        if self.home_request.is_some() {
            return;
        }
        self.home_error = None;
        let request = self.services.search_home();
        self.home_request = Some(cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| {
                view.home_request = None;
                match result {
                    Ok(home) => view.home = Some(home),
                    Err(EditError::SessionRejected) => cx.emit(GlobalSearchEvent::SessionRejected),
                    Err(error) => view.home_error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load(&mut self, append: bool, debounce: bool, cx: &mut Context<Self>) {
        self.search_generation += 1;
        self.search_request = None;
        self.search_error = None;
        // Back restores the loaded range, but re-reads it under current access.
        let restore = (!append && !debounce)
            .then_some(self.page.as_ref())
            .flatten()
            .map(|page| {
                (
                    page.results.len(),
                    self.scroll.offset(),
                    page.results
                        .get(self.active_result)
                        .map(|row| row.key.clone()),
                )
            });
        if !append {
            self.page = None;
        }
        if !self.searching() || !self.active {
            cx.notify();
            return;
        }
        let mut input = self.criteria.clone();
        if append {
            input.offset = self
                .page
                .as_ref()
                .map_or(0, |page| page.offset + page.results.len());
        }
        let generation = self.search_generation;
        let services = self.services.clone();
        let delay = Duration::from_millis(if self.quick() { 300 } else { 1000 });
        self.search_request = Some(cx.spawn(async move |view, cx| {
            if debounce {
                cx.background_executor().timer(delay).await;
            }
            let result = async {
                if let Some((count, _, _)) = &restore {
                    input.limit = input.limit.max(*count).min(100);
                }
                let mut page = services.global_search(input.clone()).await?;
                if let Some((count, _, _)) = &restore {
                    while page.has_more && page.offset + page.results.len() < *count {
                        input.offset = page.offset + page.results.len();
                        input.limit = (*count - input.offset).min(100);
                        let next = services.global_search(input.clone()).await?;
                        if next.results.is_empty() || next.offset != input.offset {
                            break;
                        }
                        merge_pages(&mut page, next);
                    }
                }
                Ok(page)
            }
            .await;
            _ = view.update(cx, |view, cx| {
                if view.search_generation != generation {
                    return;
                }
                view.search_request = None;
                match result {
                    Ok(page) => {
                        if let Some(previous) = view.page.as_mut().filter(|_| append) {
                            merge_pages(previous, page);
                        } else {
                            if let Some((_, offset, key)) = restore {
                                view.active_result = page
                                    .results
                                    .iter()
                                    .position(|row| Some(&row.key) == key.as_ref())
                                    .unwrap_or(0);
                                view.scroll.set_offset(offset);
                            }
                            view.page = Some(page);
                        }
                    }
                    Err(EditError::SessionRejected) => cx.emit(GlobalSearchEvent::SessionRejected),
                    Err(error) => view.search_error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn load_suggestions(&mut self, cx: &mut Context<Self>) {
        self.suggestions_request = None;
        self.suggestions.clear();
        let query = &self.criteria.query;
        if !self.quick() || query.is_empty() || query.contains('#') {
            return;
        }
        let prefix = query.to_lowercase();
        for recent in self.home.iter().flat_map(|home| &home.recent_searches) {
            let lower = recent.query.to_lowercase();
            if lower != prefix
                && lower.starts_with(&prefix)
                && !self
                    .suggestions
                    .iter()
                    .any(|value| value.to_lowercase() == lower)
            {
                self.suggestions.push(recent.query.clone());
                if self.suggestions.len() == 5 {
                    break;
                }
            }
        }
        let services = self.services.clone();
        let query = query.clone();
        self.suggestions_request = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let result = services.search_suggestions(query.clone()).await;
            _ = view.update(cx, |view, cx| {
                if view.quick() && view.criteria.query == query {
                    if let Ok(values) = result {
                        view.suggestions = values;
                        view.suggestions_open &= view.suggestions.len() > 1;
                        if view.suggestion_index >= view.suggestions.len() {
                            view.suggestion_index = 0;
                        }
                        cx.notify();
                    }
                    view.suggestions_request = None;
                }
            });
        }));
    }

    fn remember(&self, cx: &mut Context<Self>) {
        if !self.active || self.criteria.query.trim().encode_utf16().count() <= 2 {
            return;
        }
        let request = self.services.remember_global_search(self.criteria.clone());
        cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| match result {
                Ok(()) if view.active => view.load_home(cx),
                Err(EditError::SessionRejected) => cx.emit(GlobalSearchEvent::SessionRejected),
                Err(error) if view.active => {
                    view.action_error = Some(
                        format!(
                            "Recent search could not be saved. {}",
                            crate::home::reason(&error)
                        )
                        .into(),
                    );
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn action(
        &mut self,
        request: WorkspaceFuture<()>,
        preference: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.action_error = None;
        self.action_request = Some(cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| {
                view.action_request = None;
                view.saving = false;
                view.preference_busy = false;
                match result {
                    Ok(()) => {
                        if let (Some(home), Some(value)) = (&mut view.home, preference) {
                            home.use_quick_search_for_toolbar = value;
                            view.home_request = None;
                        } else {
                            view.home_request = None;
                            view.load_home(cx);
                        }
                    }
                    Err(EditError::SessionRejected) => cx.emit(GlobalSearchEvent::SessionRejected),
                    Err(error) => view.action_error = Some(crate::home::reason(&error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let search = self.criteria.query.trim();
        if search.is_empty() || self.action_request.is_some() {
            return;
        }
        let id = self
            .home
            .as_ref()
            .and_then(|home| {
                home.saved_searches
                    .iter()
                    .find(|entry| entry.input.query == search)
            })
            .map_or_else(Uuid::new_v4, |entry| entry.id);
        let mut units = 0;
        let name = search
            .chars()
            .take_while(|character| {
                units += character.len_utf16();
                units <= 160
            })
            .collect::<String>();
        let input = GlobalSearchInput {
            query: self.criteria.query.clone(),
            types: vec![SearchResultKind::Item],
            ..Default::default()
        };
        self.saving = true;
        let request = self.services.save_global_search(id, name, input);
        self.action(Box::pin(async move { request.await.map(|_| ()) }), None, cx);
    }

    fn toggle_preference(&mut self, cx: &mut Context<Self>) {
        if self.home.is_none() || self.action_request.is_some() {
            return;
        }
        let value = self.toolbar_mode() != SearchMode::Quick;
        self.preference_busy = true;
        self.action(
            self.services.set_quick_search_for_toolbar(value),
            Some(value),
            cx,
        );
    }

    fn select_classic_tab(
        &mut self,
        kind: Option<SearchResultKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = kind.map_or_else(GlobalSearchInput::default, |kind| GlobalSearchInput {
            types: vec![kind],
            post_filters: Vec::new(),
            file_types: Vec::new(),
            ..self.criteria.clone()
        });
        self.apply(input, window, cx);
    }

    fn relation(&mut self, relation: SearchRelation, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, sort) = match relation {
            SearchRelation::AssignedToMe => (Some(SearchResultKind::Item), SearchSort::Relevance),
            SearchRelation::MyFiles => (Some(SearchResultKind::File), SearchSort::Time),
            SearchRelation::MentionedMe => (Some(SearchResultKind::Update), SearchSort::Time),
            _ => (None, SearchSort::Relevance),
        };
        self.apply(
            GlobalSearchInput {
                relation,
                sort,
                types: kind.into_iter().collect(),
                ..Default::default()
            },
            window,
            cx,
        );
    }

    fn history(&mut self, query: String, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(
            GlobalSearchInput {
                query,
                types: vec![SearchResultKind::Item],
                ..Default::default()
            },
            window,
            cx,
        );
        self.focus_query(window, cx);
    }

    fn activate(
        &mut self,
        result: GlobalSearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result.kind {
            _ if result.archived => cx.emit(GlobalSearchEvent::Open(result)),
            SearchResultKind::Tag => {
                self.history(result.title, window, cx);
            }
            SearchResultKind::Person => {
                self.open_preview(result, window, cx);
            }
            _ => cx.emit(GlobalSearchEvent::Open(result)),
        }
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.suggestions_open {
            self.complete(self.suggestion_index, window, cx);
        } else if self.quick()
            && let Some(result) = self.results().get(self.active_result)
        {
            self.activate((*result).clone(), window, cx);
        } else if self.search_error.is_some() {
            self.load(self.page.is_some(), false, cx);
        }
    }

    fn complete(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(value) = self
            .suggestions
            .get(index)
            .or_else(|| self.suggestions.first())
            .cloned()
        {
            self.apply(
                GlobalSearchInput {
                    query: value,
                    ..self.criteria.clone()
                },
                window,
                cx,
            );
            self.focus_query(window, cx);
        }
    }

    fn keyboard(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            if !self.dismiss(window, cx) {
                cx.emit(GlobalSearchEvent::Close);
            }
            cx.stop_propagation();
            return;
        }
        if self.quick()
            && self.panel == Some(FilterPanel::Scope(Scope::Workspace))
            && self
                .filter_query
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            if self.scope_key(key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.more_open || !self.query.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        match key {
            "tab"
                if self.quick()
                    && !event.keystroke.modifiers.shift
                    && !self.suggestions.is_empty() =>
            {
                self.complete(
                    if self.suggestions_open {
                        self.suggestion_index
                    } else {
                        0
                    },
                    window,
                    cx,
                );
            }
            "right"
                if self.quick()
                    && self.suggestions.len() > 1
                    && self.query.read(cx).cursor_position().character as usize
                        >= self.criteria.query.encode_utf16().count() =>
            {
                self.suggestions_open = true;
                self.suggestion_index = 0;
            }
            "up" | "down" => {
                let (index, length) = if self.suggestions_open {
                    (&mut self.suggestion_index, self.suggestions.len())
                } else {
                    let length = self.results().len();
                    (&mut self.active_result, length)
                };
                if length == 0 {
                    return;
                }
                *index = if key == "up" {
                    index.saturating_sub(1)
                } else {
                    (*index + 1).min(length.saturating_sub(1))
                };
                if !self.suggestions_open && length > 0 {
                    self.reveal_active.set(true);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn results(&self) -> Vec<&GlobalSearchResult> {
        if self.searching() {
            self.page.iter().flat_map(|page| &page.results).collect()
        } else if self.quick() {
            self.home
                .iter()
                .flat_map(|home| &home.recently_visited)
                .filter(|row| {
                    (self.criteria.types.is_empty() || self.criteria.types.contains(&row.kind))
                        && (self.criteria.workspace_ids.is_empty()
                            || row.workspace_id.is_some_and(|workspace| {
                                self.criteria.workspace_ids.contains(&workspace)
                            }))
                        && (self.criteria.include_archived || !row.archived)
                })
                .collect()
        } else {
            Vec::new()
        }
    }
}

fn has_filters(criteria: &GlobalSearchInput) -> bool {
    !criteria.types.is_empty()
        || !criteria.workspace_ids.is_empty()
        || !criteria.board_ids.is_empty()
        || !criteria.person_ids.is_empty()
        || !criteria.group_ids.is_empty()
        || criteria.relation != SearchRelation::Any
        || criteria.date_from.is_some()
        || criteria.date_to.is_some()
        || criteria.include_archived
        || !criteria.post_filters.is_empty()
        || !criteria.file_types.is_empty()
}

fn toggle<T: PartialEq>(values: &mut Vec<T>, value: T) {
    if let Some(index) = values.iter().position(|current| *current == value) {
        values.remove(index);
    } else {
        values.push(value);
    }
}

fn merge_pages(previous: &mut GlobalSearchPage, page: GlobalSearchPage) {
    use std::collections::HashSet;
    // Live inserts can repeat a row at the page boundary. Advance by the
    // number fetched even when a duplicate is omitted from the list.
    let next = page.offset + page.results.len();
    previous.total_count = page.total_count;
    previous.has_more = page.has_more;
    previous.issues = page.issues;
    let mut keys: HashSet<_> = previous.results.iter().map(|row| row.key.clone()).collect();
    previous.results.extend(
        page.results
            .into_iter()
            .filter(|row| keys.insert(row.key.clone())),
    );
    previous.offset = next.saturating_sub(previous.results.len());
    for table in page.board_tables {
        if let Some(old) = previous
            .board_tables
            .iter_mut()
            .find(|old| old.board_id == table.board_id)
        {
            // The server projects only groups and people used on this page.
            let mut groups: HashSet<_> = old.groups.iter().map(|g| g.id.clone()).collect();
            old.groups.extend(
                table
                    .groups
                    .into_iter()
                    .filter(|g| groups.insert(g.id.clone())),
            );
            let mut people: HashSet<_> = old.people.iter().map(|p| p.id.clone()).collect();
            old.people.extend(
                table
                    .people
                    .into_iter()
                    .filter(|p| people.insert(p.id.clone())),
            );
            let mut items: HashSet<_> = old.items.iter().map(|item| item.id).collect();
            old.items
                .extend(table.items.into_iter().filter(|item| items.insert(item.id)));
            let mut cells: HashSet<_> = old
                .cells
                .iter()
                .map(|cell| (cell.item_id, cell.column_id))
                .collect();
            old.cells.extend(
                table
                    .cells
                    .into_iter()
                    .filter(|cell| cells.insert((cell.item_id, cell.column_id))),
            );
        } else {
            previous.board_tables.push(table);
        }
    }
}

#[test]
fn search_paging_keeps_new_groups_and_people_after_a_repeated_result() {
    use boardcraft_client::{SearchBoardGroup, SearchBoardTable, SearchPersonChoice};
    let page = |offset, ids: &[&str]| GlobalSearchPage {
        offset,
        results: ids
            .iter()
            .map(|id| GlobalSearchResult {
                key: id.to_string(),
                ..Default::default()
            })
            .collect(),
        board_tables: vec![SearchBoardTable {
            board_id: Uuid::from_u128(1),
            board_name: "CRM".into(),
            groups: ids
                .iter()
                .map(|id| SearchBoardGroup {
                    id: id.to_string(),
                    name: id.to_string(),
                    color: String::new(),
                })
                .collect(),
            people: ids
                .iter()
                .map(|id| SearchPersonChoice {
                    id: id.to_string(),
                    name: id.to_string(),
                })
                .collect(),
            columns: vec![],
            items: vec![],
            cells: vec![],
            labels: vec![],
        }],
        ..Default::default()
    };
    let mut first = page(0, &["a", "b"]);
    merge_pages(&mut first, page(2, &["b", "c"]));
    assert_eq!(first.results.len(), 3);
    assert_eq!(first.offset + first.results.len(), 4);
    let table = &first.board_tables[0];
    assert_eq!(table.groups.len(), 3);
    assert_eq!(table.groups[2].id, "c");
    assert_eq!(table.people.len(), 3);
    assert_eq!(table.people[2].id, "c");
}

impl Render for GlobalSearch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let quick = self.quick();
        let tight = self.touch || viewport.width <= px(760.);
        let panel = div()
            .id("global-search-panel")
            .role(Role::Dialog)
            .aria_label(if quick {
                "Quick search"
            } else {
                "Search Everything"
            })
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .overflow_hidden()
            .capture_key_down(
                cx.listener(|view, event, window, cx| view.keyboard(event, window, cx)),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(quick, |panel| {
                panel
                    .w(px(704.)
                        .min((viewport.width - px(if tight { 16. } else { 40. })).max(px(0.))))
                    .h(if tight {
                        (viewport.height - px(52.) - self.top_inset - self.bottom_inset).max(px(0.))
                    } else {
                        px(650.).min((viewport.height - px(100.)).max(px(320.)))
                    })
                    .mt(px(if tight {
                        44.
                    } else {
                        (f32::from(viewport.height) * 0.165).clamp(44., 150.)
                    }))
                    .rounded(px(if tight { 12. } else { 16. }))
                    .shadow_lg()
            })
            .when(!quick, |panel| {
                panel
                    .flex_1()
                    .mx(px(if tight { 8. } else { 24. }))
                    .mt(px(if tight { 8. } else { 18. }))
                    .mb(px(if tight { 8. } else { 0. }))
                    .px(px(if tight { 16. } else { 32. }))
                    .pt(px(26.))
                    .when(tight, |panel| panel.rounded_lg())
            })
            .child(self.query_header(tight, cx))
            .child(if quick {
                self.quick_categories(cx).into_any_element()
            } else {
                self.classic_categories(tight, cx).into_any_element()
            })
            .children((!quick && self.date_active()).then(|| self.date_range(cx)))
            .children((!quick && self.searching()).then(|| self.category_filters(cx)))
            .children((quick || self.searching()).then(|| self.filter_bar(cx)))
            .child(self.search_content(viewport.width, window, cx))
            .children(quick.then(|| self.quick_footer(tight, cx)))
            .child(
                div().absolute().right_2().top_2().child(
                    Button::new("close-search-everything")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .accessibility_label(if quick {
                            "Close quick search"
                        } else {
                            "Close Search Everything"
                        })
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(GlobalSearchEvent::Close))),
                ),
            )
            .children(self.preview.as_ref().map(|preview| {
                gpui_kit::deferred(self.preview_panel(preview, cx)).with_priority(5)
            }))
            .focus_trap("global-search-focus", &self.focus);

        div()
            .id("global-search-backdrop")
            .absolute()
            .inset_0()
            .pt(self.top_inset)
            .pb(self.bottom_inset)
            .occlude()
            .bg(if self.touch {
                cx.theme().background
            } else {
                gpui_kit::black().opacity(0.60)
            })
            .text_color(cx.theme().foreground)
            .text_sm()
            .flex()
            .flex_col()
            .when(quick, |overlay| overlay.items_center())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    if view.quick() {
                        cx.emit(GlobalSearchEvent::Close);
                    }
                    cx.stop_propagation();
                }),
            )
            .children(self.touch.then(|| self.mobile_header(cx)))
            .child(panel)
    }
}

impl GlobalSearch {
    fn mobile_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        div()
            .id("search-mobile-toolbar")
            .h(px(56.))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .child(
                Button::new("search-mobile-back")
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .accessibility_label("Back")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(GlobalSearchEvent::Close))),
            )
            .child(
                div()
                    .flex_1()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Search Everything"),
            )
            .child(
                Button::new("search-mobile-quick")
                    .ghost()
                    .icon(IconName::Search)
                    .accessibility_label("Quick Search")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(GlobalSearchEvent::Close))),
            )
            .child(
                Button::new("search-mobile-more")
                    .ghost()
                    .icon(gpui_kit::assets::IconName::Ellipsis)
                    .accessibility_label("More options")
                    .dropdown_menu(move |menu, _, _| {
                        [
                            ("Workspaces", MobileSearchCommand::Workspaces),
                            ("Home", MobileSearchCommand::Home),
                            ("Connection settings", MobileSearchCommand::Settings),
                        ]
                        .into_iter()
                        .fold(menu, |menu, (label, command)| {
                            let owner = owner.clone();
                            menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                _ = owner.update(cx, |_, cx| {
                                    cx.emit(GlobalSearchEvent::MobileCommand(command))
                                });
                            }))
                        })
                    }),
            )
    }

    fn query_header(&self, tight: bool, cx: &Context<Self>) -> impl IntoElement {
        let quick = self.quick();
        let completion = if quick {
            self.suggestions.first().and_then(|suggestion| {
                let Some(("", _, suffix)) = results::match_query(suggestion, &self.criteria.query)
                else {
                    return None;
                };
                (!suffix.is_empty()).then_some(suffix)
            })
        } else {
            None
        };
        let size = if quick {
            20.
        } else if tight {
            25.
        } else {
            32.
        };
        let leading = if quick { 40. } else { 0. };
        div()
            .relative()
            .flex_none()
            .h(px(if quick { 68. } else { 58. }))
            .flex()
            .items_center()
            .gap_2()
            .pl(px(leading))
            .pr(px(if quick { 40. } else { 0. }))
            .when(!quick, |header| {
                header
                    .border_b(px(3.))
                    .border_color(cx.theme().muted_foreground)
            })
            .children(quick.then(|| Icon::new(IconName::Search).with_size(px(24.))))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(size))
                    .children(completion.map(|suffix| {
                        div()
                            .absolute()
                            .top_0()
                            .left_2()
                            .right_0()
                            .truncate()
                            .text_size(px(size))
                            .text_color(cx.theme().muted_foreground.opacity(0.55))
                            .child(
                                div()
                                    .flex()
                                    .child(
                                        div()
                                            .text_color(cx.theme().foreground.opacity(0.))
                                            .child(self.criteria.query.clone()),
                                    )
                                    .child(suffix.to_owned()),
                            )
                    }))
                    .child(
                        Input::new(&self.query)
                            .id("global-search-query")
                            .appearance(false)
                            .aria_label("Search for anything")
                            .w_full()
                            .h(px(48.))
                            .text_size(px(size))
                            .line_height(px(size * 1.25)),
                    ),
            )
            .children((quick && self.suggestions.len() > 1).then(|| {
                Button::new("show-search-suggestions")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowRight)
                    .selected(self.suggestions_open)
                    .tooltip("Right arrow to show suggestions")
                    .accessibility_label("Show search suggestions")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.suggestions_open = !view.suggestions_open;
                        view.suggestion_index = 0;
                        view.focus_query(window, cx);
                        cx.notify();
                    }))
            }))
            .children((!self.criteria.query.is_empty()).then(|| {
                Button::new("clear-global-search-query")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .accessibility_label("Clear search")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.apply(
                            GlobalSearchInput {
                                query: String::new(),
                                ..view.criteria.clone()
                            },
                            window,
                            cx,
                        );
                        view.focus_query(window, cx);
                    }))
            }))
            .children((!quick).then(|| {
                Button::new("save-global-search")
                    .ghost()
                    .small()
                    .icon(IconName::Star)
                    .accessibility_label("Save search")
                    .disabled(
                        self.criteria.query.trim().is_empty() || self.action_request.is_some(),
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.save(cx)))
            }))
            .children(self.suggestions_open.then(|| {
                gpui_kit::deferred(
                    div()
                        .id("global-search-suggestions")
                        .absolute()
                        .top_full()
                        .left_6()
                        .right_6()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .shadow_md()
                        .p_1()
                        .flex()
                        .flex_col()
                        .role(Role::ListBox)
                        .aria_label("Search suggestions")
                        .children(self.suggestions.iter().enumerate().map(
                            |(index, suggestion)| {
                                Button::new(SharedString::from(format!("suggestion-{suggestion}")))
                                    .ghost()
                                    .icon(IconName::Search)
                                    .label(suggestion.clone())
                                    .w_full()
                                    .justify_start()
                                    .tab_stop(false)
                                    .selected(index == self.suggestion_index)
                                    .on_hover(cx.listener(move |view, hovered, _, cx| {
                                        if *hovered && view.suggestion_index != index {
                                            view.suggestion_index = index;
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.complete(index, window, cx)
                                    }))
                            },
                        )),
                )
                .with_priority(3)
            }))
    }

    fn classic_categories(&self, tight: bool, cx: &Context<Self>) -> impl IntoElement {
        let active = self
            .criteria
            .types
            .first()
            .copied()
            .filter(|_| self.criteria.types.len() == 1);
        div()
            .flex_none()
            .flex()
            .gap_2()
            .mt_4()
            .when(tight, |row| row.flex_col())
            .child(
                div()
                    .id("search-everything-categories")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .when(tight, |tabs| tabs.flex_nowrap().overflow_x_scroll())
                    .children(CLASSIC_TABS.map(|(label, kind)| {
                        Button::new(SharedString::from(format!("search-tab-{label}")))
                            .ghost()
                            .flex_none()
                            .h_8()
                            .px_4()
                            .text_base()
                            .selected(kind == active)
                            .when(kind == active, |button| {
                                button
                                    .bg(cx.theme().selection)
                                    .text_color(cx.theme().foreground)
                            })
                            .label(label)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select_classic_tab(kind, window, cx)
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .flex_none()
                    .child(self.date_toggle(cx)),
            )
    }

    fn quick_categories(&self, cx: &Context<Self>) -> impl IntoElement {
        let people = self.criteria.types.contains(&SearchResultKind::Person);
        let chip = move |kind: SearchResultKind| {
            Button::new(SharedString::from(format!("quick-search-{kind:?}")))
                .outline()
                .rounded_full()
                .small()
                .icon(kind_icon(kind))
                .label(kind_name(kind))
                .selected(self.criteria.types.contains(&kind))
                .on_click(cx.listener(move |view, _, window, cx| {
                    toggle(&mut view.criteria.types, kind);
                    view.more_open = false;
                    view.criteria_changed(cx);
                    view.focus_query(window, cx);
                }))
        };
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap_2()
            .px_6()
            .pb_2()
            .children(QUICK_TYPES.map(chip))
            .child(
                div()
                    .relative()
                    .child(
                        Button::new("quick-search-more")
                            .outline()
                            .rounded_full()
                            .small()
                            .label(if people { "People" } else { "More" })
                            .child(Icon::new(IconName::ChevronDown).with_size(px(15.)))
                            .selected(people)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.more_open = !view.more_open;
                                view.panel = None;
                                cx.notify();
                            })),
                    )
                    .children(self.more_open.then(|| {
                        gpui_kit::deferred(
                            div()
                                .absolute()
                                .top_full()
                                .left_0()
                                .bg(cx.theme().popover)
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded_md()
                                .shadow_md()
                                .p_1()
                                .child(chip(SearchResultKind::Person)),
                        )
                        .with_priority(3)
                    })),
            )
    }

    fn search_content(
        &self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = self.results();
        let searching = self.searching();
        let quick = self.quick();
        // The virtualized result list is the only scroll owner while rows are
        // shown. Its statics and the Load more footer stay outside that scroll.
        let list_owns_scroll = !quick && !rows.is_empty();
        let load = self.search_request.is_some();
        div()
            .id("global-search-content")
            .flex_1()
            .min_h_0()
            .when(quick, |content| {
                content
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .px_4()
            })
            .when(!quick && !list_owns_scroll, |content| {
                content.track_scroll(&self.scroll).overflow_y_scroll()
            })
            .when(list_owns_scroll, |content| {
                content.flex().flex_col().min_h_0()
            })
            .children(self.action_error.as_ref().map(|message| {
                div()
                    .id("global-search-action-error")
                    .role(Role::Alert)
                    .p_2()
                    .text_color(cx.theme().danger)
                    .child(message.clone())
            }))
            .children(self.home_error.as_ref().map(|message| {
                self.problem(
                    "search-home-retry",
                    message.clone(),
                    cx.listener(|view, _, _, cx| view.load_home(cx)),
                    cx,
                )
            }))
            .children((!searching && !quick).then(|| self.classic_home(width, cx)))
            .children((searching || quick).then(|| {
                div()
                    .pt_3()
                    .pb_4()
                    .when(quick || list_owns_scroll, |content| {
                        content.flex().flex_col().flex_1().min_h_0()
                    })
                    .when(quick, |content| content.px_2())
                    .children((!searching).then(|| {
                        div()
                            .mb_2()
                            .text_color(cx.theme().muted_foreground)
                            .child("Recently visited")
                    }))
                    .children(self.page.as_ref().map(|page| {
                        div()
                            .mb_2()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} result{}",
                                page.total_count,
                                if page.total_count == 1 { "" } else { "s" }
                            ))
                    }))
                    .children(self.search_error.as_ref().map(|message| {
                        self.problem(
                            "global-search-retry",
                            message.clone(),
                            cx.listener(|view, _, _, cx| view.load(view.page.is_some(), false, cx)),
                            cx,
                        )
                    }))
                    .children(self.page.iter().flat_map(|page| &page.issues).map(|issue| {
                        div()
                            .id(SharedString::from(format!("search-issue-{issue}")))
                            .role(Role::Alert)
                            .p_2()
                            .text_color(cx.theme().warning)
                            .child(issue.clone())
                    }))
                    .children((load && self.page.is_none()).then(|| {
                        div()
                            .p_6()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(Spinner::new())
                            .child("Searching across your work…")
                    }))
                    .children(
                        (!load
                            && self.search_error.is_none()
                            && rows.is_empty()
                            && if searching {
                                self.page.is_some()
                            } else {
                                self.home.is_some()
                            })
                        .then(|| {
                            div()
                                .p_8()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child(
                                    Icon::new(IconName::Search)
                                        .with_size(px(38.))
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                    if searching {
                                        "No results found"
                                    } else {
                                        "Your recently visited items will appear here"
                                    },
                                ))
                                .child(div().text_color(cx.theme().muted_foreground).child(
                                    if searching {
                                        "Try another search or change your filters."
                                    } else {
                                        "Open a board or item to find it here next time."
                                    },
                                ))
                        }),
                    )
                    .children(
                        (!rows.is_empty()).then(|| self.render_results(&rows, width, window, cx)),
                    )
                    .children(self.page.as_ref().filter(|page| page.has_more).map(|_| {
                        Button::new("load-global-search-more")
                            .ghost()
                            .label(if load {
                                "Loading more…"
                            } else {
                                "Load more results"
                            })
                            .disabled(load)
                            .on_click(cx.listener(|view, _, _, cx| view.load(true, false, cx)))
                    }))
            }))
    }

    fn classic_home(&self, width: Pixels, cx: &Context<Self>) -> impl IntoElement {
        let narrow = self.touch || width < px(760.);
        let stack = self.touch || width < px(480.);
        let block = |width| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .min_w_0()
                .w(px(width))
                .when(stack, |block| block.w_full())
        };
        let title = |label, icon, color| {
            div()
                .mb_4()
                .flex()
                .items_center()
                .gap_2()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(Icon::new(icon).with_size(px(20.)).text_color(color))
                .child(label)
        };
        let medium = !narrow && width <= px(1280.);
        let column = if narrow {
            ((f32::from(width) - 68.) / 2.).max(0.)
        } else if medium {
            ((f32::from(width) - 350.) / 2.).clamp(190., 365.)
        } else {
            270.
        };
        let related =
            block(if narrow {
                column
            } else if medium {
                170.
            } else {
                180.
            })
            .child(title("Related to me", IconName::User, cx.theme().warning))
            .child(div().flex().flex_wrap().children(RELATIONS.map(
                |(relation, label, symbol)| {
                    Button::new(SharedString::from(format!("search-related-{relation:?}")))
                        .ghost()
                        .w(if stack {
                            gpui_kit::relative(0.5)
                        } else {
                            gpui_kit::relative(1.)
                        })
                        .justify_start()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(symbol).with_size(px(18.)))
                                .child(label),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.relation(relation, window, cx)
                        }))
                },
            )));
        let saved = block(column)
            .child(title("Saved Searches", IconName::Star, cx.theme().success))
            .children(
                self.home
                    .as_ref()
                    .filter(|home| home.saved_searches.is_empty())
                    .map(|_| {
                        div()
                            .px_2()
                            .text_color(cx.theme().muted_foreground)
                            .child("No saved searches yet.")
                    }),
            )
            .children(
                self.home
                    .iter()
                    .flat_map(|home| &home.saved_searches)
                    .map(|saved| {
                        let query = saved.input.query.clone();
                        let id = saved.id;
                        div()
                            .id(SharedString::from(format!("saved-search-row-{id}")))
                            .flex()
                            .items_center()
                            .child(
                                Button::new(SharedString::from(format!(
                                    "saved-global-search-{id}"
                                )))
                                .ghost()
                                .flex_1()
                                .min_w_0()
                                .justify_start()
                                .icon(IconName::Star)
                                .child(div().truncate().child(saved.name.clone()))
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        view.history(query.clone(), window, cx)
                                    },
                                )),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "delete-global-search-{id}"
                                )))
                                .ghost()
                                .small()
                                .icon(IconName::Close)
                                .accessibility_label(format!("Delete saved search {}", saved.name))
                                .disabled(self.action_request.is_some())
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.action(
                                            view.services.delete_global_search(id),
                                            None,
                                            cx,
                                        );
                                    },
                                )),
                            )
                    }),
            );
        let recent = block(column)
            .child(title("Recent Searches", IconName::Clock, cx.theme().link))
            .children(
                self.home
                    .as_ref()
                    .map_or(Some("Loading recent searches…"), |home| {
                        home.recent_searches
                            .is_empty()
                            .then_some("Your recent searches will appear here.")
                    })
                    .map(|text| {
                        div()
                            .px_2()
                            .text_color(cx.theme().muted_foreground)
                            .child(text)
                    }),
            )
            .children(
                self.home
                    .iter()
                    .flat_map(|home| home.recent_searches.iter().take(6))
                    .map(|recent| {
                        let query = recent.query.clone();
                        Button::new(SharedString::from(format!(
                            "recent-global-search-{}",
                            recent.id
                        )))
                        .ghost()
                        .w_full()
                        .justify_start()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(IconName::Search).with_size(px(16.)))
                                .child(div().truncate().child(recent.query.clone())),
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| view.history(query.clone(), window, cx),
                        ))
                    }),
            )
            .children(
                self.home
                    .as_ref()
                    .filter(|home| !home.recent_searches.is_empty())
                    .map(|_| {
                        Button::new("clear-recent-searches")
                            .ghost()
                            .small()
                            .label("Clear recent searches")
                            .text_color(cx.theme().link)
                            .justify_start()
                            .disabled(self.action_request.is_some())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.action(view.services.clear_recent_searches(), None, cx)
                            }))
                    }),
            );
        let promo = block(if narrow { column } else { 290. })
            .when(medium, |block| block.ml(px(200.)).mt_4())
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().selection)
            .rounded_md()
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Icon::new(IconName::Search).with_size(px(16.)))
                    .child("Search faster"),
            )
            .child(
                div()
                    .my_3()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("use-quick-search")
                            .primary()
                            .small()
                            .label("Use quick search")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.switch_mode(SearchMode::Quick, window, cx)
                            })),
                    )
                    .child(keycap("Ctrl", cx))
                    .child(keycap("K", cx)),
            )
            .child(
                Switch::new("use-quick-search-for-toolbar")
                    .small()
                    .label("Use for toolbar search")
                    .checked(self.toolbar_mode() == SearchMode::Quick)
                    .disabled(
                        self.home.is_none()
                            || self.preference_busy
                            || self.action_request.is_some(),
                    )
                    .on_change(cx.listener(|view, _, _, cx| view.toggle_preference(cx))),
            );
        div()
            .pt(px(if narrow { 28. } else { 78. }))
            .pb_10()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(if narrow { 16. } else { 30. }))
                    .when(medium, |grid| grid.max_w(px(960.)))
                    .items_start()
                    .when(stack, |grid| grid.flex_col().gap_7())
                    .child(related)
                    .child(saved)
                    .child(recent)
                    .child(promo),
            )
            .children(
                self.home
                    .as_ref()
                    .filter(|home| !home.people.is_empty())
                    .map(|home| {
                        div()
                            .mt_10()
                            .flex()
                            .gap_4()
                            .items_center()
                            .when(narrow, |row| row.flex_col().items_start())
                            .child(div().text_lg().child("People Search:"))
                            .child(div().flex().flex_wrap().gap_3().children(
                                home.people.iter().take(10).map(|person| {
                                    let person_id = person.id.clone();
                                    Button::new(SharedString::from(format!(
                                        "search-home-person-{person_id}"
                                    )))
                                    .ghost()
                                    .rounded_full()
                                    .size(px(40.))
                                    .bg(cx.theme().accent)
                                    .label(initials(&person.name))
                                    .accessibility_label(format!(
                                        "Search items related to {}",
                                        person.name
                                    ))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.apply(
                                            GlobalSearchInput {
                                                types: vec![SearchResultKind::Item],
                                                person_ids: vec![person_id.clone()],
                                                ..Default::default()
                                            },
                                            window,
                                            cx,
                                        );
                                    }))
                                }),
                            ))
                    }),
            )
    }

    fn quick_footer(&self, tight: bool, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .px(px(if tight { 14. } else { 24. }))
            .py(px(if tight { 10. } else { 12. }))
            .border_t_1()
            .border_color(cx.theme().border)
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(keycap("↑", cx))
                    .child(keycap("↓", cx))
                    .child("to navigate")
                    .child(keycap("Enter", cx))
                    .child("to select"),
            )
            .child(
                Button::new("open-search-everything")
                    .outline()
                    .small()
                    .label("Open classic search")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.switch_mode(SearchMode::Classic, window, cx)
                    })),
            )
            .child(
                Button::new("set-global-search-default")
                    .primary()
                    .small()
                    .label(if self.toolbar_mode() == SearchMode::Quick {
                        "Use classic search by default"
                    } else {
                        "Make Quick Search default"
                    })
                    .disabled(
                        self.home.is_none()
                            || self.preference_busy
                            || self.action_request.is_some(),
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_preference(cx))),
            )
    }

    fn problem(
        &self,
        id: &'static str,
        message: SharedString,
        retry: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("{id}-error")))
            .role(Role::Alert)
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .text_color(cx.theme().danger)
            .child(message)
            .child(
                Button::new(id)
                    .outline()
                    .small()
                    .label("Retry")
                    .on_click(retry),
            )
    }
}

fn keycap(text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .rounded_sm()
        .border_1()
        .border_color(cx.theme().border)
        .px_1()
        .text_xs()
        .child(text)
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect()
}

fn kind_name(kind: SearchResultKind) -> &'static str {
    match kind {
        SearchResultKind::Board => "Boards",
        SearchResultKind::Item => "Items",
        SearchResultKind::Update => "Updates",
        SearchResultKind::File => "Files",
        SearchResultKind::Person => "People",
        SearchResultKind::Tag => "Tags",
        SearchResultKind::Document => "Documents",
        SearchResultKind::Workspace => "Workspaces",
        SearchResultKind::Dashboard => "Dashboards",
        SearchResultKind::Agent => "Agents",
    }
}

fn kind_icon(kind: SearchResultKind) -> IconName {
    match kind {
        SearchResultKind::Board => IconName::PanelsTopLeft,
        SearchResultKind::Item => IconName::PanelsTopLeft,
        SearchResultKind::Update => IconName::MessageSquare,
        SearchResultKind::File => IconName::File,
        SearchResultKind::Person => IconName::User,
        SearchResultKind::Tag => IconName::Tag,
        SearchResultKind::Document => IconName::FileText,
        SearchResultKind::Workspace => IconName::PanelsTopLeft,
        SearchResultKind::Dashboard => IconName::LayoutDashboard,
        SearchResultKind::Agent => IconName::Search,
    }
}
