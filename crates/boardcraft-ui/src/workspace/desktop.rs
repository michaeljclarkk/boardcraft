//! The desktop presentation shared by the native window and browser.
use super::*;
use gpui_kit::{
    Anchor, AnyElement, Focusable, ScrollHandle,
    assets::IconName,
    base::Selectable,
    component::{Icon, Theme, ThemeMode, popover::Popover},
    prelude::FluentBuilder,
    relative, rgb,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum WorkspaceTab {
    Recents,
    #[default]
    Content,
    Collaborators,
}

pub(super) struct Desktop {
    pub(super) settings_open: bool,
    account_open: bool,
    account_focus: FocusHandle,
    theme_menu_open: bool,
    pub(super) search_open: bool,
    pub(super) theme_loading: bool,
    pub(super) theme_saving: bool,
    pub(super) theme_message: String,
    catalogue_loading: bool,
    catalogue_message: String,
    query: Entity<InputState>,
    global_query: Entity<InputState>,
    tab: WorkspaceTab,
    favorites_only: bool,
    scroll: ScrollHandle,
    my_work: Option<MyWorkData>,
}

impl Desktop {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let global_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search for anything…"));
        for input in [&query, &global_query] {
            cx.subscribe(input, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            settings_open: false,
            account_open: false,
            account_focus: cx.focus_handle().tab_stop(true),
            theme_menu_open: false,
            search_open: false,
            theme_loading: false,
            theme_saving: false,
            theme_message: String::new(),
            catalogue_loading: false,
            catalogue_message: String::new(),
            query,
            global_query,
            tab: WorkspaceTab::default(),
            favorites_only: false,
            scroll: ScrollHandle::new(),
            my_work: None,
        }
    }
}

impl Workspace {
    pub(super) fn load_desktop_theme(&mut self, cx: &mut Context<Self>) {
        self.desktop.theme_loading = true;
        let appearance = self.session.platform_appearance();
        let request = self.services.theme("web", appearance);
        cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| {
                view.desktop.theme_loading = false;
                match result {
                    Ok(theme) => {
                        view.apply_theme(theme, cx);
                        view.platform_appearance_changed(cx);
                    }
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(error) => {
                        view.desktop.theme_message =
                            format!("Theme could not load. {}", home::reason(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Called by the host when the OS appearance changes.
    pub fn platform_appearance_changed(&mut self, cx: &mut Context<Self>) {
        if self.presentation.is_touch() {
            return;
        }
        let Some(theme) = self
            .settings
            .theme
            .as_mut()
            .filter(|theme| theme.preference == "system")
        else {
            return;
        };
        let (palette, mode) = if self.session.platform_appearance() == "light" {
            ("light", ThemeMode::Light)
        } else {
            ("dark", ThemeMode::Dark)
        };
        if theme.palette.mode != palette {
            theme.palette.mode = palette.into();
            if mode == ThemeMode::Dark {
                crate::apply_desktop_dark_theme(false, cx);
            } else {
                Theme::change(mode, None, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn settings_visible(&self) -> bool {
        self.desktop.settings_open || matches!(self.page, Page::AppSettings)
    }

    fn open_desktop_settings(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.desktop.account_open = false;
        self.desktop.theme_menu_open = false;
        self.desktop.settings_open = true;
        self.settings.section = section;
        self.settings.page = NotificationsPage::Root;
        self.settings_scroll.set_offset(Default::default());
        self.settings_focus.focus(window, cx);
        self.load_settings(cx);
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.profile_title.dismiss();
        self.settings.section = SettingsSection::Main;
        if self.desktop.settings_open {
            self.desktop.settings_open = false;
            self.desktop.account_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn desktop_settings(&self, cx: &mut Context<Self>) -> SettingsContent {
        let weak = cx.weak_entity();
        SettingsContent::new(
            self.settings.clone(),
            home::Palette::from_theme(cx),
            px(0.),
            String::new(),
            self.settings_email.clone(),
            self.settings_scroll.clone(),
            self.session.user_presentation(),
        )
        .desktop(self.settings_focus.clone())
        .profile_title_input(self.settings_title.clone())
        .on_event(move |event, window, cx| {
            _ = weak.update(cx, |view, cx| {
                view.settings_event(event, window, cx);
                if matches!(
                    event,
                    SettingsEvent::OpenProfile
                        | SettingsEvent::OpenNotifications
                        | SettingsEvent::OpenLanguage
                        | SettingsEvent::OpenPassword
                ) {
                    view.settings_scroll.set_offset(Default::default());
                }
            });
        })
    }

    fn account_name(&self) -> &str {
        self.settings
            .profile
            .as_ref()
            .map(|profile| profile.name.as_str())
            .or_else(|| self.home.as_ref().map(|home| home.person_name.as_str()))
            .unwrap_or("Account")
    }

    pub(super) fn desktop_top_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let initials = home::initials(self.account_name());
        let unread = self.home.as_ref().map_or(0, |home| home.unread);
        let weak = cx.weak_entity();
        let content = weak.clone();
        let popup = Popover::new("desktop-account-menu")
            .anchor(Anchor::TopRight)
            .offset(px(8.))
            .open(self.desktop.account_open)
            .on_open_change(move |open, _, cx| {
                _ = weak.update(cx, |view, cx| {
                    view.desktop.account_open = *open;
                    if !open {
                        view.desktop.theme_menu_open = false;
                    }
                    cx.notify();
                });
            })
            .trigger(
                Button::new("desktop-account")
                    .ghost()
                    .track_focus(&self.desktop.account_focus)
                    .accessibility_label(format!("Account menu, {}", self.account_name()))
                    .rounded_full()
                    .p_0()
                    .size(px(38.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size_full()
                            .rounded_full()
                            .bg(cx.theme().primary)
                            .text_color(cx.theme().primary_foreground)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(initials),
                    ),
            )
            .content(move |_, window, cx| {
                let Some(view) = content.upgrade() else {
                    return div().into_any_element();
                };
                view.update(cx, |view, cx| {
                    view.account_menu(window, cx).into_any_element()
                })
            });
        let narrow = window.viewport_size().width < px(680.);
        div()
            .id("desktop-top-bar")
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .h(px(50.))
            .when(narrow, |bar| bar.px_3().gap_2())
            .when(!narrow, |bar| bar.px_6())
            .bg(cx.theme().sidebar)
            .child(Icon::new(IconName::Box).text_color(cx.theme().primary))
            .child(
                div()
                    .min_w_0()
                    .when(narrow, |search| search.flex_1())
                    .when(!narrow, |search| search.absolute().left_1_4().right_1_4())
                    .flex()
                    .justify_center()
                    .child(self.desktop_search(narrow, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .when(narrow, |actions| actions.gap_1())
                    .when(!narrow, |actions| actions.gap_4())
                    .child(
                        Button::new("notifications")
                            .ghost()
                            .icon(IconName::Bell)
                            .accessibility_label("Notifications")
                            .children((unread > 0).then(|| {
                                div()
                                    .px_1()
                                    .rounded_full()
                                    .bg(cx.theme().primary)
                                    .text_color(cx.theme().primary_foreground)
                                    .text_xs()
                                    .child(unread.to_string())
                            }))
                            .on_click(
                                cx.listener(|view, _, window, cx| view.open_inbox(window, cx)),
                            ),
                    )
                    .child(popup),
            )
    }

    fn account_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |title: &'static str| {
            div()
                .px_2()
                .py_1()
                .text_color(cx.theme().muted_foreground)
                .child(title)
        };
        let row = |id: &'static str, label: &'static str, icon: IconName| {
            Button::new(id)
                .ghost()
                .w_full()
                .icon(icon)
                .accessibility_label(label)
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let profile = row("desktop-my-profile", "My profile", IconName::UserRound).on_click(
            cx.listener(|view, _, window, cx| {
                view.open_desktop_settings(SettingsSection::Profile, window, cx);
            }),
        );
        let notifications = row(
            "desktop-notification-settings",
            "Notification settings",
            IconName::Bell,
        )
        .on_click(cx.listener(|view, _, window, cx| {
            view.open_desktop_settings(SettingsSection::Notifications, window, cx);
        }));
        let theme = row("desktop-change-theme", "Change theme", IconName::Moon)
            .aria_expanded(self.desktop.theme_menu_open)
            .child(IconName::ChevronRight)
            .on_click(cx.listener(|view, _, _, cx| {
                view.desktop.theme_menu_open = !view.desktop.theme_menu_open;
                cx.notify();
            }));
        div()
            .id("desktop-account-menu-content")
            .w(px(424.).min((window.viewport_size().width - px(24.)).max(px(0.))))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .p_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.account_name().to_owned()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(concat!("boardcraft ", env!("CARGO_PKG_VERSION"))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .p_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(label("Account"))
                            .child(profile)
                            .child(
                                row("desktop-api-keys", "API keys", IconName::Key).disabled(true),
                            )
                            .child(row("desktop-trash", "Trash", IconName::Trash).disabled(true))
                            .child(
                                row("desktop-archive", "Archive", IconName::Archive).disabled(true),
                            )
                            .child(row("desktop-teams", "Teams", IconName::Users).disabled(true))
                            .child(
                                row(
                                    "desktop-administration",
                                    "Administration",
                                    IconName::Settings,
                                )
                                .disabled(true),
                            )
                            .child(row("logout", "Log out", IconName::LogOut).on_click(
                                cx.listener(|view, _, _, cx| {
                                    view.desktop.account_open = false;
                                    view.desktop.theme_menu_open = false;
                                    cx.emit(WorkspaceEvent::LogOut);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(label("Explore"))
                            .child(
                                row("desktop-sidekick", "Sidekick", IconName::Sparkles)
                                    .disabled(true),
                            )
                            .child(
                                row("desktop-chats", "Chats", IconName::MessageCircle)
                                    .disabled(true),
                            )
                            .child(
                                row("desktop-catch-up", "Catch up", IconName::Inbox).disabled(true),
                            )
                            .child(notifications)
                            .child(theme)
                            .children(self.desktop.theme_menu_open.then(|| self.theme_menu(cx))),
                    ),
            )
            .children((!self.desktop.theme_message.is_empty()).then(|| {
                div()
                    .p_2()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.desktop.theme_message.clone())
            }))
    }

    fn theme_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preference = self
            .settings
            .theme
            .as_ref()
            .map_or("night", |theme| theme.preference.as_str());
        div()
            .id("desktop-theme-menu")
            .ml_2()
            .py_1()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .children(
                [
                    ("light", "Light"),
                    ("dark", "Dark"),
                    ("night", "Night"),
                    ("system", "System default"),
                ]
                .map(|(id, text)| {
                    Button::new(SharedString::from(format!("desktop-theme-{id}")))
                        .ghost()
                        .w_full()
                        .justify_start()
                        .label(text)
                        .selected(id == preference)
                        .children((id == preference).then_some(IconName::Check))
                        .disabled(self.desktop.theme_saving)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.select_theme(id.into(), cx);
                        }))
                }),
            )
    }

    fn desktop_search(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let state = weak.clone();
        Popover::new("desktop-search")
            .anchor(Anchor::TopLeft)
            .open(self.desktop.search_open)
            .track_focus(&self.desktop.global_query.read(cx).focus_handle(cx))
            .on_open_change(move |open, _, cx| {
                _ = state.update(cx, |view, cx| {
                    view.desktop.search_open = *open;
                    cx.notify();
                });
            })
            .trigger(
                Button::new("desktop-search-trigger")
                    .ghost()
                    .icon(IconName::Search)
                    .justify_start()
                    .w(px(if narrow { 155. } else { 400. }))
                    .rounded_full()
                    .bg(cx.theme().accent)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child("Search for anything…"),
                    )
                    .children((!narrow).then(|| {
                        div()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().border)
                            .px_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Ctrl K")
                    })),
            )
            .content(move |_, window, cx| {
                let Some(view) = weak.upgrade() else {
                    return div().into_any_element();
                };
                view.update(cx, |view, cx| {
                    view.search_results(window, cx).into_any_element()
                })
            })
    }

    fn search_results(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.desktop.global_query.read(cx).value();
        let query = value.trim().to_lowercase();
        let mut panel = div()
            .w(px(400.).min((window.viewport_size().width - px(24.)).max(px(0.))))
            .flex()
            .flex_col()
            .gap_1()
            .child(Input::new(&self.desktop.global_query).aria_label("Search boards"));
        if query.is_empty() || "people".contains(&query) {
            panel = panel.child(Button::new("people").ghost().label("People").on_click(
                cx.listener(|view, _, window, cx| {
                    view.desktop.search_open = false;
                    view.open_people(window, cx);
                }),
            ));
        }
        if !query.is_empty() {
            if let Some(board) = self.services.parse_board_link(value.trim()) {
                panel = panel.child(
                    Button::new("open-board-link")
                        .ghost()
                        .label("Open board link")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.desktop.search_open = false;
                            view.navigate(Some(BoardDestination::board(board)), window, cx);
                        })),
                );
            }
            let mut matches = self
                .boards
                .iter()
                .filter(|board| board.name.to_lowercase().contains(&query))
                .peekable();
            if matches.peek().is_none() {
                panel = panel.child(div().p_2().child("No matching boards."));
            }
            panel = panel.children(
                matches
                    .take(12)
                    .map(|board| self.asset_button(board, "search-board", cx)),
            );
        }
        panel
    }

    pub(super) fn load_workspace_catalogue(&mut self, cx: &mut Context<Self>) {
        if self.desktop.catalogue_loading {
            return;
        }
        self.desktop.catalogue_loading = true;
        self.desktop.catalogue_message.clear();
        let request = self.services.home(self.session.platform_appearance());
        let workspace = self.quick_search_workspace.as_ref().map(|(id, _)| *id);
        let services = self.services.clone();
        cx.spawn(async move |view, cx| {
            let result = request.await;
            let boards = if workspace.is_some() {
                Some(services.list_boards().await)
            } else {
                None
            };
            _ = view.update(cx, |view, cx| {
                view.desktop.catalogue_loading = false;
                match result {
                    Ok(home) => {
                        view.navigation.update(cx, |navigation, cx| {
                            navigation.set_workspaces(&home.workspaces, cx);
                        });
                        view.home = Some(home);
                    }
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(error) => {
                        view.desktop.catalogue_message =
                            format!("Could not load workspaces. {}", home::reason(&error));
                    }
                }
                if let Some(boards) = boards
                    && view.quick_search_workspace.as_ref().map(|(id, _)| *id) == workspace
                {
                    match boards {
                        Ok(boards) => view.boards = boards,
                        Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                        Err(error) => {
                            view.desktop.catalogue_message =
                                format!("Could not load workspace boards. {}", home::reason(&error))
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn manage_workspace(
        &mut self,
        workspace: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            return;
        }
        let previous = self.navigation.read(cx).current_workspace();
        self.navigation.update(cx, |navigation, cx| {
            navigation.show_workspace(workspace, window, cx)
        });
        if previous != Some(workspace) || !matches!(self.page, Page::ManageWorkspace) {
            self.desktop.tab = WorkspaceTab::Content;
            self.desktop.favorites_only = false;
            self.desktop
                .query
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.desktop.scroll.set_offset(Default::default());
        }
        self.page = Page::ManageWorkspace;
        self.message.clear();
        self.share = false;
        self.load_workspace_catalogue(cx);
        cx.notify();
    }

    pub(super) fn browse_workspaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        self.page = Page::WorkspaceDirectory;
        self.message.clear();
        self.share = false;
        self.desktop
            .query
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.desktop.scroll.set_offset(Default::default());
        self.load_workspace_catalogue(cx);
        cx.notify();
    }

    fn workspace_status(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        (!self.desktop.catalogue_message.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .pb_3()
                .child(self.desktop.catalogue_message.clone())
                .child(
                    Button::new("retry-workspaces")
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(|view, _, _, cx| view.load_workspace_catalogue(cx))),
                )
        })
    }

    pub(super) fn render_workspace_directory(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let query = self.desktop.query.read(cx).value().trim().to_lowercase();
        let mut list = div().flex().flex_wrap().gap_3();
        if let Some(home) = &self.home {
            let mut workspaces = home
                .workspaces
                .iter()
                .filter(|workspace| workspace.name.to_lowercase().contains(&query))
                .peekable();
            if workspaces.peek().is_none() {
                list = list.child("No matching workspaces.");
            }
            list =
                list.children(workspaces.map(|workspace| {
                    let id = workspace.id;
                    Button::new(SharedString::from(format!("directory-workspace-{id}")))
                        .outline()
                        .w(px(240.))
                        .justify_start()
                        .child(workspace_badge(&workspace.name, false))
                        .child(workspace.name.clone())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.manage_workspace(id, window, cx)
                        }))
                }));
        } else if self.desktop.catalogue_loading {
            list = list.child("Loading workspaces…");
        }
        div()
            .id("desktop-workspace-directory")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.desktop.scroll)
            .p(px(40.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_4()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Workspaces"),
                    )
                    .child(
                        Button::new("directory-add-workspace")
                            .label("Add workspace")
                            .disabled(true),
                    ),
            )
            .child(
                div()
                    .w(px(320.))
                    .mb_4()
                    .child(Input::new(&self.desktop.query).aria_label("Search workspaces")),
            )
            .children(self.workspace_status(cx))
            .child(list)
    }

    pub(super) fn render_manage_workspace(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let selected = self.quick_search_workspace.as_ref();
        let workspace = selected
            .map(|(id, _)| *id)
            .or_else(|| self.navigation.read(cx).current_workspace());
        let title = selected
            .map(|(_, title)| title.as_str())
            .unwrap_or_else(|| {
                workspace
                    .and_then(|workspace| {
                        self.home
                            .as_ref()?
                            .workspaces
                            .iter()
                            .find(|entry| entry.id == workspace)
                    })
                    .map_or("Workspace", |entry| entry.name.as_str())
            });
        let cover = (window.viewport_size().height * 0.18).clamp(px(124.), px(205.));
        let inset = (window.viewport_size().width * 0.04).clamp(px(20.), px(64.));
        let title_size = (window.viewport_size().width * 0.021).clamp(px(21.), px(34.));
        let tabs = div()
            .flex()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(
                [
                    (WorkspaceTab::Recents, "Recents"),
                    (WorkspaceTab::Content, "Content"),
                    (WorkspaceTab::Collaborators, "Collaborators"),
                ]
                .map(|(tab, label)| {
                    let selected = self.desktop.tab == tab;
                    div()
                        .border_b_2()
                        .border_color(if selected {
                            cx.theme().primary
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .child(
                            Button::new(SharedString::from(format!("workspace-tab-{label}")))
                                .ghost()
                                .label(label)
                                .selected(selected)
                                .h(px(42.))
                                .px_4()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.desktop.tab = tab;
                                    cx.notify();
                                })),
                        )
                }),
            )
            .child(
                Button::new("workspace-permissions")
                    .ghost()
                    .label("Permissions")
                    .disabled(true)
                    .h(px(42.))
                    .px_4(),
            );
        let panel = match self.desktop.tab {
            WorkspaceTab::Content => self.workspace_assets(workspace, cx),
            WorkspaceTab::Recents => self.workspace_recents(workspace, cx),
            WorkspaceTab::Collaborators => self.workspace_collaborators(cx),
        };
        div()
            .id("desktop-manage-workspace")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.desktop.scroll)
            .child(div().h(cover).bg(gpui_kit::white()))
            .child(
                div()
                    .px(inset)
                    .pb(px(40.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .min_h(px(84.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .gap_5()
                                    .child(div().mt(px(-18.)).child(workspace_badge(title, true)))
                                    .child(
                                        div()
                                            .text_size(title_size)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title.to_owned()),
                                    ),
                            )
                            .child(self.workspace_actions()),
                    )
                    .child(div().mt_3().mb_4().child(tabs))
                    .children(self.workspace_status(cx))
                    .child(panel),
            )
    }

    fn workspace_actions(&self) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("workspace-share")
                    .outline()
                    .label("Share")
                    .disabled(true),
            )
            .child(
                Button::new("workspace-invite")
                    .ghost()
                    .icon(IconName::UserRound)
                    .accessibility_label("Invite to this workspace")
                    .disabled(true),
            )
            .child(
                Button::new("workspace-join")
                    .primary()
                    .label("Join workspace")
                    .disabled(true),
            )
            .child(
                Button::new("workspace-actions")
                    .ghost()
                    .icon(IconName::Ellipsis)
                    .accessibility_label("Manage workspace actions")
                    .dropdown_menu(|menu, window, cx| {
                        menu.item(PopupMenuItem::new("Rename workspace").disabled(true))
                            .submenu("Change type", window, cx, |menu, _, _| {
                                menu.item(PopupMenuItem::new("Open workspace").disabled(true))
                                    .item(PopupMenuItem::new("Closed workspace").disabled(true))
                            })
                            .item(PopupMenuItem::new("Leave workspace").disabled(true))
                            .item(PopupMenuItem::new("Delete workspace").disabled(true))
                    }),
            )
    }

    fn workspace_assets(&self, workspace: Option<Uuid>, cx: &mut Context<Self>) -> AnyElement {
        let query = self.desktop.query.read(cx).value().trim().to_lowercase();
        let mut boards = self
            .boards
            .iter()
            .filter(|board| {
                Some(board.workspace_id) == workspace
                    && board.name.to_lowercase().contains(&query)
                    && (!self.desktop.favorites_only || self.is_favorite(board.id))
            })
            .collect::<Vec<_>>();
        boards.sort_by_cached_key(|board| board.name.to_lowercase());
        let border = cx.theme().border;
        let field = |label: &'static str| div().w(relative(0.17)).min_w_0().child(label);
        let header = div()
            .flex()
            .items_center()
            .px_4()
            .h(px(38.))
            .border_b_1()
            .border_color(border)
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().w(relative(0.32)).child("Asset name"))
            .child(field("Creator"))
            .child(field("Creation date"))
            .child(field("Last modified"))
            .child(field("Folder"));
        let filters = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div().w(px(152.)).child(
                            Input::new(&self.desktop.query)
                                .small()
                                .aria_label("Search assets"),
                        ),
                    )
                    .child(
                        Button::new("workspace-asset-filters")
                            .ghost()
                            .label("Filters")
                            .selected(self.desktop.favorites_only)
                            .dropdown_menu(move |menu, _, _| {
                                let mut menu = menu;
                                for (label, favorites) in [
                                    ("All assets", false),
                                    ("Boards", false),
                                    ("Favorites", true),
                                ] {
                                    let weak = filters.clone();
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, _, cx| {
                                            _ = weak.update(cx, |view, cx| {
                                                view.desktop.favorites_only = favorites;
                                                cx.notify();
                                            });
                                        },
                                    ));
                                }
                                menu.item(PopupMenuItem::new("Templates").disabled(true))
                            }),
                    ),
            )
            .child(
                div()
                    .id("workspace-assets-scroll")
                    .border_1()
                    .border_color(border)
                    .rounded_lg()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .min_w(px(600.))
                            .child(header)
                            .children(boards.iter().map(|board| {
                                div()
                                    .flex()
                                    .items_center()
                                    .px_4()
                                    .h(px(38.))
                                    .border_b_1()
                                    .border_color(border)
                                    .child(
                                        div().w(relative(0.32)).min_w_0().child(self.asset_button(
                                            board,
                                            "workspace-asset",
                                            cx,
                                        )),
                                    )
                                    .child(field("—"))
                                    .child(field("—"))
                                    .child(field("—"))
                                    .child(field("—"))
                            })),
                    ),
            )
            .children(boards.is_empty().then_some("No matching assets."))
            .into_any_element()
    }

    fn workspace_recents(&self, workspace: Option<Uuid>, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col();
        if let Some(home) = &self.home {
            let mut recent = home
                .recent
                .iter()
                .filter_map(|row| {
                    self.boards.iter().find(|board| {
                        board.id == row.board_id && Some(board.workspace_id) == workspace
                    })
                })
                .peekable();
            if recent.peek().is_none() {
                list = list.child("No recently visited boards in this workspace.");
            }
            let border = cx.theme().border;
            list = list.children(recent.map(|board| {
                let id = board.id;
                let favorite = self.is_favorite(id);
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .py_2()
                    .px_1()
                    .border_b_1()
                    .border_color(border)
                    .child(self.asset_button(board, "workspace-recent", cx))
                    .child(
                        Button::new(SharedString::from(format!("workspace-favorite-{id}")))
                            .ghost()
                            .icon(if favorite {
                                IconName::StarFill
                            } else {
                                IconName::Star
                            })
                            .accessibility_label(format!(
                                "{} {}",
                                if favorite {
                                    "Remove from favorites"
                                } else {
                                    "Add to favorites"
                                },
                                board.name
                            ))
                            .disabled(self.home_saving_favorite)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.toggle_home_favorite(id, !favorite, cx)
                            })),
                    )
            }));
        } else if self.desktop.catalogue_loading {
            list = list.child("Loading recent boards…");
        }
        list.children((!self.home_message.is_empty()).then(|| self.home_message.clone()))
            .into_any_element()
    }

    fn workspace_collaborators(&self, cx: &App) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Users"))
            .child(
                div()
                    .flex()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(
                        ["Name & title", "Email", "Workspace role"]
                            .map(|label| div().flex_1().child(label)),
                    ),
            )
            .child("Workspace collaborators are unavailable.")
            .into_any_element()
    }

    fn is_favorite(&self, id: Uuid) -> bool {
        self.home
            .as_ref()
            .is_some_and(|home| home.favorites.iter().any(|board| board.board_id == id))
    }

    fn asset_button(
        &self,
        board: &BoardSummary,
        scope: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        let id = board.id;
        Button::new(SharedString::from(format!("{scope}-{id}")))
            .ghost()
            .w_full()
            .icon(IconName::PanelsTopLeft)
            .accessibility_label(board.name.clone())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(board.name.clone()),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if scope == "search-board" {
                    view.desktop.search_open = false;
                }
                view.navigate(Some(BoardDestination::board(id)), window, cx);
            }))
    }

    pub(super) fn open_desktop_my_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let generation = self.begin_auxiliary(Page::MyWork, window, cx);
        let request = self.services.my_work();
        self.requests.push(cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| {
                if generation != view.generation || !matches!(view.page, Page::MyWork) {
                    return;
                }
                view.finish_auxiliary(cx);
                match result {
                    Ok(data) => view.desktop.my_work = Some(data),
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(error) => view.message = home::reason(&error).to_owned(),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn render_desktop_my_work(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(BoardHeader::new("My Work"));
        if self.pending {
            body = body.child("Loading My Work…");
        } else if !self.message.is_empty() {
            body = body.child(Button::new("retry-my-work").label("Retry").on_click(
                cx.listener(|view, _, window, cx| view.open_desktop_my_work(window, cx)),
            ));
        } else if let Some(data) = &self.desktop.my_work {
            if data.items.is_empty() {
                body = body.child("No assigned items.");
            }
            for item in &data.items {
                let id = item.item_id;
                let board = item.board_id;
                body = body.child(
                    Button::new(SharedString::from(format!("my-work-item-{id}")))
                        .ghost()
                        .justify_start()
                        .label(item.item_name.clone())
                        .child(item.board_name.clone())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.navigate(Some(BoardDestination::board(board)), window, cx);
                            view.pending_item = Some(id);
                        })),
                );
            }
        }
        body
    }
}

pub(crate) fn workspace_badge(name: &str, large: bool) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(if large { 92. } else { 20. }))
        .rounded(px(if large { 23. } else { 5. }))
        .bg(rgb(0xf43d99))
        .text_color(gpui_kit::white())
        .font_weight(FontWeight::BOLD)
        .text_size(px(if large { 48. } else { 13. }))
        .child(
            name.chars()
                .next()
                .map(|letter| letter.to_uppercase().to_string())
                .unwrap_or_default(),
        )
}
