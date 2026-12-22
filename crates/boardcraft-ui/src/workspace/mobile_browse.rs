//! Full-width phone lists for workspaces and favorite boards.

use super::*;
use crate::{board_search::filter_workspace_boards, home::Palette, navigation::add_content_menu};
use gpui_kit::{
    FontWeight, ListSizingBehavior, Pixels, Size, TestSupportExt,
    assets::IconName,
    component::{Icon, VirtualListScrollHandle, spinner::Spinner, v_virtual_list},
    px, size,
};

#[derive(Clone, Copy)]
pub(super) enum Origin {
    Home,
    QuickSearch,
    GlobalSearch,
}

pub(super) enum Section {
    Workspaces,
    Favorites,
    Workspace { id: Uuid, name: String },
}

impl Section {
    fn title(&self) -> &str {
        match self {
            Self::Workspaces => "Workspaces",
            Self::Favorites => "My favorites",
            Self::Workspace { name, .. } => name,
        }
    }

    fn placeholder(&self) -> &'static str {
        match self {
            Self::Workspaces => "Search for a workspace",
            _ => "Search boards",
        }
    }
}

struct ListDraft {
    search_open: bool,
    search: Entity<InputState>,
    _search_events: Subscription,
    scroll: VirtualListScrollHandle,
}

impl ListDraft {
    fn new(
        placeholder: &'static str,
        search_open: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let scroll = VirtualListScrollHandle::new();
        let search_scroll = scroll.clone();
        let search_events = cx.subscribe(&search, move |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                search_scroll.set_offset(Default::default());
                cx.notify();
            }
        });
        Self {
            search_open,
            search,
            _search_events: search_events,
            scroll,
        }
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "The browse catalogue is a single retained screen state and is replaced as a whole"
)]
enum Catalogue {
    Loading,
    Ready {
        home: HomeData,
        boards: Vec<BoardRecord>,
    },
    Failed(&'static str),
}

pub(super) struct MobileBrowse {
    section: Section,
    origin: Origin,
    return_focus: Option<FocusHandle>,
    draft: ListDraft,
    parent: Option<ListDraft>,
    catalogue: Catalogue,
    access: Option<sharing::Access>,
}

impl Workspace {
    pub(super) fn is_browsing_favorites(&self) -> bool {
        matches!(self.page, Page::MobileBrowse)
            && self
                .mobile_browse
                .as_ref()
                .is_some_and(|browse| matches!(browse.section, Section::Favorites))
    }

    pub(super) fn open_mobile_browse(
        &mut self,
        section: Section,
        origin: Origin,
        show_search: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.presentation.is_touch() || self.is_busy(cx) {
            return;
        }
        let draft = ListDraft::new(section.placeholder(), show_search, window, cx);
        self.mobile_browse = Some(MobileBrowse {
            section,
            origin,
            return_focus: window.focused(cx),
            draft,
            parent: None,
            catalogue: Catalogue::Loading,
            access: None,
        });
        self.show_mobile_browse(window, cx);
        if show_search {
            self.focus_mobile_browse_search(window, cx);
        }
    }

    pub(super) fn open_mobile_workspace(
        &mut self,
        id: Uuid,
        name: Option<String>,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name
            .or_else(|| {
                self.home
                    .as_ref()?
                    .workspaces
                    .iter()
                    .find(|workspace| workspace.id == id)
                    .map(|workspace| workspace.name.clone())
            })
            .unwrap_or_else(|| "Workspace".into());
        self.open_mobile_browse(Section::Workspace { id, name }, origin, false, window, cx);
    }

    fn select_mobile_workspace(
        &mut self,
        id: Uuid,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browse) = &mut self.mobile_browse else {
            return;
        };
        if !matches!(browse.section, Section::Workspaces) {
            return;
        }
        browse.section = Section::Workspace { id, name };
        let draft = ListDraft::new(browse.section.placeholder(), false, window, cx);
        browse.parent = Some(std::mem::replace(&mut browse.draft, draft));
        self.show_mobile_browse(window, cx);
    }

    pub(super) fn return_to_mobile_browse(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mobile_browse.is_none() {
            return false;
        }
        self.show_mobile_browse(window, cx);
        true
    }

    fn show_mobile_browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.destination = None;
        self.table = None;
        self.item_screen = None;
        self.item_events.clear();
        self.pending_item = None;
        self.pending = false;
        self.share = false;
        self.message.clear();
        self.page = Page::MobileBrowse;
        self.focus.focus(window, cx);
        cx.emit(WorkspaceEvent::BoardChanged(None));
        self.load_mobile_catalogue(cx);
    }

    pub(super) fn load_mobile_catalogue(&mut self, cx: &mut Context<Self>) {
        let Some(browse) = &mut self.mobile_browse else {
            return;
        };
        let workspace = match browse.section {
            Section::Workspace { id, .. } => Some(id),
            _ => None,
        };
        browse.access = None;
        browse.catalogue = Catalogue::Loading;
        self.generation += 1;
        let generation = self.generation;
        self.requests.clear();
        let services = self.services.clone();
        let appearance = self.session.platform_appearance().to_owned();
        self.requests.push(cx.spawn(async move |view, cx| {
            let result = async {
                let home = services.home(&appearance).await?;
                let (boards, access) = if let Some(id) = workspace {
                    let (boards, access) = futures::join!(
                        services.list_boards(),
                        services.directory(sharing::read(id))
                    );
                    if matches!(access, Err(EditError::SessionRejected)) {
                        return Err(EditError::SessionRejected);
                    }
                    (boards?, access.ok())
                } else {
                    (Vec::new(), None)
                };
                Ok::<_, EditError>((home, boards, access))
            }
            .await;
            _ = view.update(cx, |view, cx| {
                if view.generation != generation || !matches!(view.page, Page::MobileBrowse) {
                    return;
                }
                let Some(browse) = &mut view.mobile_browse else {
                    return;
                };
                browse.catalogue = match result {
                    Ok((home, boards, access)) => {
                        browse.access = access;
                        if let Section::Workspace { id, name } = &mut browse.section
                            && let Some(workspace) =
                                home.workspaces.iter().find(|workspace| workspace.id == *id)
                        {
                            name.clone_from(&workspace.name);
                        }
                        Catalogue::Ready { home, boards }
                    }
                    Err(EditError::SessionRejected) => {
                        cx.emit(WorkspaceEvent::SessionRejected);
                        return;
                    }
                    Err(error) => Catalogue::Failed(home::reason(&error)),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn close_mobile_browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(browse) = &mut self.mobile_browse
            && let Some(draft) = browse.parent.take()
        {
            browse.section = Section::Workspaces;
            browse.draft = draft;
            self.show_mobile_browse(window, cx);
            return;
        }
        let browse = self.mobile_browse.take();
        browse
            .as_ref()
            .and_then(|browse| browse.return_focus.as_ref())
            .unwrap_or(&self.focus)
            .focus(window, cx);
        match browse.map(|browse| browse.origin) {
            Some(Origin::QuickSearch) => self.open_quick_search(window, cx),
            Some(Origin::GlobalSearch) => self.resume_global_search(window, cx),
            _ => self.open_home(cx),
        }
    }

    fn focus_mobile_browse_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(browse) = &self.mobile_browse {
            browse
                .draft
                .search
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn toggle_mobile_browse_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browse) = &mut self.mobile_browse else {
            return;
        };
        browse.draft.search_open = !browse.draft.search_open;
        if browse.draft.search_open {
            self.focus_mobile_browse_search(window, cx);
        } else {
            browse
                .draft
                .search
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn render_mobile_browse(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut screen = div()
            .id("mobile-browse")
            .test_support()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0();
        if let Some(browse) = &self.mobile_browse {
            let data = match &browse.catalogue {
                Catalogue::Ready { home, .. } => Some(home),
                _ => self.home.as_ref(),
            };
            let palette = data
                .map(|home| Palette::from_server_screen(&home.theme))
                .unwrap_or_else(|| Palette::from_theme(cx));
            let title = browse.section.title();
            screen = screen
                .pt(self.safe_top)
                .bg(palette.background)
                .text_color(palette.foreground)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(64.))
                        .flex_shrink_0()
                        .px_2()
                        .gap_2()
                        .child(
                            Button::new("mobile-browse-back")
                                .ghost()
                                .size(px(44.))
                                .text_color(palette.foreground)
                                .icon(IconName::ArrowLeft)
                                .accessibility_label("Back")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.close_mobile_browse(window, cx)
                                })),
                        )
                        .child(
                            div()
                                .id("mobile-browse-title")
                                .test_support()
                                .aria_label(title.to_owned())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.to_owned()),
                        )
                        .child(
                            Button::new("mobile-browse-search")
                                .ghost()
                                .size(px(44.))
                                .text_color(palette.foreground)
                                .icon(if browse.draft.search_open {
                                    IconName::Close
                                } else {
                                    IconName::Search
                                })
                                .accessibility_label(if browse.draft.search_open {
                                    "Close search"
                                } else {
                                    "Search"
                                })
                                .aria_expanded(browse.draft.search_open)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.toggle_mobile_browse_search(window, cx)
                                })),
                        ),
                )
                .when_some(browse.access.as_ref(), |s, page| {
                    if let Section::Workspace { id, .. } = browse.section {
                        s.child(self.workspace_actions(id, Some(page), cx))
                    } else { s }
                })
                .children(match (&browse.section, &browse.catalogue) {
                    (Section::Workspaces,Catalogue::Ready{home,..}) if home.can_create_board => Some(
                        div().flex().flex_wrap().gap_2().px_4().py_2()
                            .child(Button::new("mobile-add-workspace").outline().label("Add workspace").on_click(cx.listener(|v,_,w,cx|v.edit_workspace(WorkspaceAction::Create,w,cx))))
                            .child(Button::new("mobile-restore-workspace").outline().label("View archived & deleted workspaces").on_click(cx.listener(|v,_,w,cx|v.edit_workspace(WorkspaceAction::Recovery,w,cx))))
                    ),
                    (Section::Workspace { id, .. }, Catalogue::Ready { home, .. })
                        if home.can_create_board && home.workspaces.iter().any(|w| w.id == *id) =>
                    {
                        let owner = cx.weak_entity();
                        let create=owner.clone();
                        Some(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .px_4()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Content"))
                                .child(add_content_menu(Some(*id), false, true, move |w,cx|{
                                    _=create.update(cx,|v,cx|v.edit_workspace(WorkspaceAction::Create,w,cx));
                                },move |id, import, w, cx| {
                                    let _ = owner.update(cx, |view, cx| {
                                        if matches!(
                                            view.mobile_browse.as_ref().map(|browse| &browse.section),
                                            Some(Section::Workspace { id: current, .. }) if *current == id
                                        ) && matches!(view.page, Page::MobileBrowse) {
                                            if import {
                                                view.open_new_board_for_import(id, w, cx);
                                            } else {
                                                view.open_new_board(id, w, cx);
                                            }
                                        }
                                    });
                                })),
                        )
                    }
                    _ => None,
                })
                .children(browse.draft.search_open.then(|| {
                    div().px_4().pb_2().child(
                        Input::new(&browse.draft.search)
                            .id("mobile-browse-query")
                            .role(Role::SearchInput)
                            .aria_label(browse.section.placeholder())
                            .w_full()
                            .h(px(44.))
                            .rounded_lg()
                            .bg(palette.surface)
                            .text_color(palette.foreground)
                            .prefix(Icon::new(IconName::Search).text_color(palette.secondary)),
                    )
                }))
                .child(browse.render_list(window, self.safe_bottom, palette, cx));
        }
        screen
    }
}

impl MobileBrowse {
    fn render_list(
        &self,
        window: &Window,
        bottom: gpui_kit::Pixels,
        palette: Palette,
        cx: &Context<Workspace>,
    ) -> impl IntoElement {
        let list = div()
            .id("mobile-browse-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_4()
            .pb(bottom + px(16.));
        let (home, boards) = match &self.catalogue {
            Catalogue::Loading => {
                return list.child(div().p_3().child(Spinner::new().color(palette.accent)));
            }
            Catalogue::Failed(message) => {
                return list.child(
                    div().p_3().flex().flex_col().gap_2().child(*message).child(
                        Button::new("mobile-browse-retry")
                            .label("Retry")
                            .on_click(cx.listener(|view, _, _, cx| view.load_mobile_catalogue(cx))),
                    ),
                );
            }
            Catalogue::Ready { home, boards } => (home, boards),
        };
        let query = self.draft.search.read(cx).value();
        let query = query.trim().to_lowercase();
        let mut entries = Vec::new();
        let empty_message = match &self.section {
            Section::Workspaces => {
                for workspace in home
                    .workspaces
                    .iter()
                    .filter(|workspace| workspace.name.to_lowercase().contains(&query))
                {
                    let id = workspace.id;
                    let name = workspace.name.clone();
                    entries.push(BrowseEntry::Workspace { id, name });
                }
                if home.workspaces.is_empty() {
                    "No workspaces available"
                } else {
                    "No matching workspaces"
                }
            }
            Section::Favorites => {
                for board in home
                    .favorites
                    .iter()
                    .filter(|board| board.name.to_lowercase().contains(&query))
                {
                    entries.push(BrowseEntry::Board {
                        id: board.board_id,
                        plugin: None,
                        name: board.name.clone(),
                        subtitle: Some(board.workspace_name.clone()),
                    });
                }
                if home.favorites.is_empty() {
                    "No favorite boards"
                } else {
                    "No matching boards"
                }
            }
            Section::Workspace { id, .. } => {
                if !home.workspaces.iter().any(|workspace| workspace.id == *id)
                    && !boards.iter().any(|board| board.workspace_id == *id)
                {
                    return list.child(
                        div()
                            .p_3()
                            .text_color(palette.secondary)
                            .child("Destination unavailable"),
                    );
                }
                for board in filter_workspace_boards(boards, Some(*id), &query) {
                    entries.push(BrowseEntry::Board {
                        id: board.id,
                        plugin: board.plugin,
                        name: board.name,
                        subtitle: None,
                    });
                }
                if query.is_empty() {
                    "No boards"
                } else {
                    "No matching boards"
                }
            }
        };
        if entries.is_empty() {
            return list.child(
                div()
                    .p_3()
                    .text_color(palette.secondary)
                    .child(empty_message),
            );
        }
        let width = window.viewport_size().width;
        let sizes: Vec<Size<Pixels>> = entries
            .iter()
            .map(|entry| size(px(0.), browse_entry_height(entry, width, window)))
            .collect();
        let sizes = Rc::new(sizes);
        let rows = v_virtual_list(
            cx.entity(),
            "mobile-browse-rows",
            sizes,
            move |_view, visible, _w, cx| {
                visible
                    .map(|index| match &entries[index] {
                        BrowseEntry::Workspace { id, name } => {
                            let id = *id;
                            let name = name.clone();
                            browse_row(
                                format!("mobile-browse-workspace-{id}"),
                                &name,
                                None,
                                "▦",
                                palette,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select_mobile_workspace(id, name.clone(), window, cx)
                            }))
                            .into_any_element()
                        }
                        BrowseEntry::Board {
                            id,
                            name,
                            subtitle,
                            plugin,
                        } => board_row(
                            *id,
                            name,
                            subtitle.as_deref(),
                            plugin.as_deref(),
                            palette,
                            cx,
                        )
                        .into_any_element(),
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.draft.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        list.child(rows)
    }
}

enum BrowseEntry {
    Workspace {
        id: Uuid,
        name: String,
    },
    Board {
        id: Uuid,
        plugin: Option<String>,
        name: String,
        subtitle: Option<String>,
    },
}

fn browse_entry_height(entry: &BrowseEntry, width: Pixels, window: &Window) -> Pixels {
    let (name, has_subtitle) = match entry {
        BrowseEntry::Workspace { name, .. } => (name.as_str(), false),
        BrowseEntry::Board { name, subtitle, .. } => (name.as_str(), subtitle.is_some()),
    };
    let text_width = (width - px(124.)).max(px(1.));
    let lines = wrapped_line_count(window, name, px(16.), FontWeight::NORMAL, 2, text_width);
    let height = px(16.) + px(lines as f32 * 21.) + px(if has_subtitle { 24. } else { 0. });
    height.max(px(56.))
}

fn wrapped_line_count(
    window: &Window,
    text: &str,
    font_size: Pixels,
    weight: FontWeight,
    clamp: usize,
    width: Pixels,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = font_size.into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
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
        .unwrap_or(1)
}

fn board_row(
    id: Uuid,
    name: &str,
    subtitle: Option<&str>,
    plugin: Option<&str>,
    palette: Palette,
    cx: &Context<Workspace>,
) -> Button {
    browse_row(
        match plugin {
            Some(plugin) => format!("plugin-{plugin}-{id}"),
            None => format!("mobile-browse-board-{id}"),
        },
        name,
        subtitle,
        "▤",
        palette,
    )
    .on_click(cx.listener(move |view, _, window, cx| {
        view.navigate(Some(BoardDestination::board(id)), window, cx)
    }))
}

fn browse_row(
    id: String,
    name: &str,
    subtitle: Option<&str>,
    symbol: &'static str,
    palette: Palette,
) -> Button {
    Button::new(SharedString::from(id))
        .ghost()
        .w_full()
        .h_auto()
        .min_h(px(56.))
        .px_2()
        .py_2()
        .gap_3()
        .accessibility_label(name.to_owned())
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(36.))
                .flex_shrink_0()
                .rounded_lg()
                .bg(palette.surface)
                .text_lg()
                .text_color(palette.accent)
                .child(symbol),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .whitespace_normal()
                        .line_height(px(21.))
                        .max_h(px(42.))
                        .overflow_hidden()
                        .text_base()
                        .text_color(palette.foreground)
                        .child(name.to_owned()),
                )
                .children(subtitle.map(|subtitle| {
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(palette.secondary)
                        .child(subtitle.to_owned())
                })),
        )
        .child(Icon::new(IconName::ChevronRight).text_color(palette.secondary))
}

impl Workspace {
    pub(super) fn after_mobile_workspace_change(
        &mut self,
        entry: boardcraft_client::teams::WorkspaceEntry,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin = self
            .mobile_browse
            .as_ref()
            .map_or(Origin::Home, |b| b.origin);
        let next = if entry.active {
            Some((entry.id, entry.name))
        } else {
            self.mobile_browse
                .as_ref()
                .and_then(|b| match &b.catalogue {
                    Catalogue::Ready { home, .. } => home
                        .workspaces
                        .iter()
                        .find(|item| item.id != entry.id && item.is_active())
                        .map(|item| (item.id, item.name.clone())),
                    _ => None,
                })
        };
        if let Some((id, name)) = next {
            self.open_mobile_workspace(id, Some(name), origin, w, cx);
        } else {
            self.open_mobile_browse(Section::Workspaces, origin, false, w, cx);
        }
    }
}
