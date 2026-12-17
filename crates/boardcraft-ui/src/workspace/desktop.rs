//! The desktop presentation shared by the native window and browser.
use super::*;
use boardcraft_mobile_edit_client::{UserDateFormat, WorkspaceAsset, WorkspaceCollaborator};
use gpui_kit::{
    Anchor, AnyElement, ScrollHandle, TestSupportExt, WeakEntity,
    assets::IconName,
    base::Selectable,
    canvas,
    component::{
        Icon, IndexPath,
        popover::Popover,
        select::{Select, SelectEvent, SelectItem, SelectState},
    },
    prelude::FluentBuilder,
    relative, rgb,
};
use std::{cell::Cell, collections::HashMap, time::Duration};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum WorkspaceTab {
    Recents,
    #[default]
    Content,
    Collaborators,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AssetFilter {
    All,
    Boards,
    Templates,
    Favorites,
}

impl AssetFilter {
    fn matches(self, asset: &WorkspaceAsset) -> bool {
        match self {
            Self::All => true,
            Self::Boards => !asset.is_template,
            Self::Templates => asset.is_template,
            Self::Favorites => asset.favorite,
        }
    }
}

impl SelectItem for AssetFilter {
    type Value = Self;

    fn title(&self) -> SharedString {
        match self {
            Self::All => "All assets",
            Self::Boards => "Boards",
            Self::Templates => "Templates",
            Self::Favorites => "Favorites",
        }
        .into()
    }

    fn value(&self) -> &Self {
        self
    }
}

struct WorkspaceManagement {
    id: Uuid,
    details: Option<Result<WorkspaceDetails, EditError>>,
    access: Option<sharing::Access>,
    request: Option<Task<()>>,
}

#[derive(Default)]
struct FrameRate {
    painted_frames: Rc<Cell<Option<u32>>>,
    fps: u32,
}

impl FrameRate {
    fn record_paint(count: Rc<Cell<Option<u32>>>, view: WeakEntity<Self>, cx: &App) {
        if let Some(frames) = count.get() {
            count.set(Some(frames + 1));
            return;
        }
        count.set(Some(1));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            let mut sampled_at = executor.now();
            loop {
                executor.timer(Duration::from_millis(500)).await;
                let now = executor.now();
                let frames = count.get().unwrap_or_default();
                // Require consecutive paints so the counter's own update can settle at zero.
                let fps = if frames > 1 {
                    (f64::from(frames) / (now - sampled_at).as_secs_f64()).round() as u32
                } else {
                    0
                };
                count.set((fps > 0).then_some(0));
                sampled_at = now;
                let updated = view.update(cx, |view, cx| {
                    if view.fps != fps {
                        view.fps = fps;
                        cx.notify();
                    }
                });
                if fps == 0 || updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Render for FrameRate {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.painted_frames.clone();
        let view = cx.weak_entity();
        let accessible_value: SharedString =
            format!("{} rendered frames per second", self.fps).into();
        div()
            .id("desktop-frame-rate")
            .role(Role::Label)
            .aria_label(accessible_value.clone())
            .aria_value(accessible_value)
            .test_support()
            .relative()
            .w(px(56.))
            .text_right()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format!("{} FPS", self.fps))
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), _, cx| Self::record_paint(count, view, cx),
                )
                .absolute()
                .size(px(1.)),
            )
    }
}

pub(super) struct Desktop {
    pub(super) settings_open: bool,
    pub(super) account_open: bool,
    account_focus: FocusHandle,
    theme_menu_open: bool,
    pub(super) theme_loading: bool,
    catalogue_loading: bool,
    catalogue_message: String,
    query: Entity<InputState>,
    tab: WorkspaceTab,
    management: Option<WorkspaceManagement>,
    filter: Entity<SelectState<Vec<AssetFilter>>>,
    filters_visible: bool,
    scroll: ScrollHandle,
    frame_rate: Option<Entity<FrameRate>>,
}

impl Desktop {
    pub(super) fn new(
        presentation: UiPresentation,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let filter = cx.new(|cx| {
            SelectState::new(
                vec![
                    AssetFilter::All,
                    AssetFilter::Boards,
                    AssetFilter::Templates,
                    AssetFilter::Favorites,
                ],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        cx.subscribe(&filter, |_, _, _: &SelectEvent<_>, cx| cx.notify())
            .detach();
        cx.subscribe(&query, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            settings_open: false,
            account_open: false,
            account_focus: cx.focus_handle().tab_stop(true),
            theme_menu_open: false,
            theme_loading: false,
            catalogue_loading: false,
            catalogue_message: String::new(),
            query,
            tab: WorkspaceTab::default(),
            management: None,
            filter,
            filters_visible: false,
            scroll: ScrollHandle::new(),
            frame_rate: (!cfg!(target_os = "windows") && !presentation.is_touch())
                .then(|| cx.new(|_| FrameRate::default())),
        }
    }
}

impl Workspace {
    pub(super) fn load_workspace_theme(&mut self, cx: &mut Context<Self>) {
        let mobile = self.presentation.is_touch();
        self.desktop.theme_loading = !mobile;
        let appearance = self.session.platform_appearance();
        let request = self
            .services
            .theme(if mobile { "app" } else { "web" }, appearance);
        cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| {
                view.desktop.theme_loading = false;
                match result {
                    Ok(theme) if !view.settings.theme_saving && view.settings.theme.is_none() => {
                        view.apply_theme(theme, cx);
                    }
                    Ok(_) => {}
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(error) if view.settings.theme.is_none() && !view.settings.theme_saving => {
                        view.settings.theme_message =
                            format!("Theme could not load. {}", home::reason(&error));
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Called by the host when the OS appearance changes.
    pub fn platform_appearance_changed(&mut self, cx: &mut Context<Self>) {
        let appearance = self.session.platform_appearance();
        match &self.settings.theme {
            Some(state) if state.preference == "system" && state.palette.mode != appearance => {
                self.apply_theme(state.clone(), cx);
            }
            None if self.home.is_none() => {
                crate::apply_board_theme(Some(appearance == "light"), cx)
            }
            _ => {}
        }
    }

    pub(super) fn settings_visible(&self) -> bool {
        self.desktop.settings_open || matches!(self.page, Page::AppSettings)
    }

    pub(super) fn open_desktop_settings(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.desktop.account_open = false;
        self.desktop.theme_menu_open = false;
        self.desktop.settings_open = true;
        self.settings.section = section;
        self.sync_pal(window, cx);
        cx.emit(WorkspaceEvent::PersonalSettingsChanged(
            section.path().map(str::to_owned),
        ));
        self.settings.page = NotificationsPage::Root;
        self.settings_scroll.set_offset(Default::default());
        self.settings_focus.focus(window, cx);
        self.load_settings(cx);
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_personal_editors();
        self.settings.profile_title.dismiss();
        self.settings.section = SettingsSection::Main;
        if self.desktop.settings_open {
            self.desktop.settings_open = false;
            cx.emit(WorkspaceEvent::PersonalSettingsChanged(None));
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
        let picture = self.account_picture(38.);
        let unread = self.inbox.as_ref().map_or_else(|| self.home.as_ref().map_or(0, |home| home.unread), |inbox| inbox.unread);
        let weak = cx.weak_entity();
        let content = weak.clone();
        let popup = Popover::new("desktop-account-menu")
            .anchor(Anchor::TopRight)
            .offset(px(8.))
            .open(self.desktop.account_open)
            .on_open_change(move |open, _, cx| {
                _ = weak.update(cx, |view, cx| {
                    view.desktop.account_open = *open;
                    if *open {
                        view.load_settings(cx);
                    }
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
                            .child(picture.unwrap_or_else(|| div().child(home::initials(self.account_name())))),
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
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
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
                    .children(self.desktop.frame_rate.clone())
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
                                row("desktop-api-keys", "API keys", IconName::Key)
                                    .disabled(
                                        self.settings
                                            .profile
                                            .as_ref()
                                            .is_some_and(|p| p.role == "guest"),
                                    )
                                    .on_click(cx.listener(|v, _, w, cx| v.open_api_keys(w, cx))),
                            )
                            .child(row("desktop-trash", "Trash", IconName::Trash).disabled(true))
                            .child(
                                row("desktop-archive", "Archive", IconName::Archive).disabled(true),
                            )
                            .child(
                                row("desktop-teams", "Teams", IconName::Users)
                                    .disabled(
                                        self.settings
                                            .profile
                                            .as_ref()
                                            .is_some_and(|p| p.role == "guest"),
                                    )
                                    .on_click(
                                        cx.listener(|view, _, w, cx| view.open_teams(None, w, cx)),
                                    ),
                            )
                            .when(
                                self.settings
                                    .profile
                                    .as_ref()
                                    .is_some_and(|p| p.role == "owner"),
                                |menu| {
                                    menu.child(
                                        row(
                                            "desktop-administration",
                                            "Administration",
                                            IconName::Settings,
                                        )
                                        .on_click(
                                            cx.listener(|view, _, w, cx| view.open_users(w, cx)),
                                        ),
                                    )
                                },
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
                            .child(row("desktop-pal", "Pal", IconName::Sparkles).disabled(true))
                            .child(
                                row("desktop-chats", "Chats", IconName::MessageCircle).on_click(
                                    cx.listener(|view, _, w, cx| {
                                        view.desktop.account_open = false;
                                        view.desktop.theme_menu_open = false;
                                        view.open_workspace_chats(None, w, cx);
                                    }),
                                ),
                            )
                            .child(
                                row("desktop-dont-miss", "Don't Miss", IconName::Inbox).on_click(
                                    cx.listener(|view, _, w, cx| {
                                        view.desktop.account_open = false;
                                        view.open_dont_miss(w, cx);
                                    }),
                                ),
                            )
                            .child(notifications)
                            .child(theme)
                            .children(self.desktop.theme_menu_open.then(|| self.theme_menu(cx))),
                    ),
            )
            .children((!self.settings.theme_message.is_empty()).then(|| {
                div()
                    .p_2()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.settings.theme_message.clone())
            }))
    }

    fn theme_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preference = self
            .settings
            .theme
            .as_ref()
            .map_or("system", |theme| theme.preference.as_str());
        div()
            .id("desktop-theme-menu")
            .ml_2()
            .py_1()
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .children(crate::theme::CHOICES.map(|(id, text)| {
                Button::new(SharedString::from(format!("desktop-theme-{id}")))
                    .ghost()
                    .w_full()
                    .justify_start()
                    .label(text)
                    .selected(id == preference)
                    .children((id == preference).then_some(IconName::Check))
                    .disabled(self.settings.theme_saving)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.select_theme(id.into(), cx);
                    }))
            }))
    }

    fn desktop_search(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
            }))
            .on_click(cx.listener(|view, _, window, cx| {
                let mode = view.global_search.read(cx).toolbar_mode();
                view.open_global_search(mode, None, window, cx);
            }))
    }

    pub(super) fn load_workspace_catalogue(&mut self, cx: &mut Context<Self>) {
        if matches!(self.page, Page::ManageWorkspace) {
            self.load_workspace_details(cx);
        }
        if self.desktop.catalogue_loading {
            return;
        }
        self.desktop.catalogue_loading = true;
        self.desktop.catalogue_message.clear();
        let request = self.services.home(self.session.platform_appearance());
        cx.spawn(async move |view, cx| {
            let result = request.await;
            _ = view.update(cx, |view, cx| {
                view.desktop.catalogue_loading = false;
                match result {
                    Ok(home) => {
                        view.navigation.update(cx, |navigation, cx| {
                            navigation.set_workspaces(&home.workspaces, home.can_create_board, cx);
                        });
                        view.home = Some(home);
                        if let Some(table) = &view.table {
                            view.set_table_selection_boards(table, cx);
                        }
                    }
                    Err(EditError::SessionRejected) => cx.emit(WorkspaceEvent::SessionRejected),
                    Err(error) => {
                        view.desktop.catalogue_message =
                            format!("Could not load workspaces. {}", home::reason(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_workspace_details(&mut self, cx: &mut Context<Self>) {
        let Some(management) = self.desktop.management.as_mut() else {
            return;
        };
        if matches!(management.details, Some(Err(_))) {
            management.details = None;
        }
        let id = management.id;
        let details = self.services.workspace_details(id);
        let access = self.services.directory(sharing::read(id));
        let boards = self.services.list_boards();
        management.request = Some(cx.spawn(async move |view, cx| {
            let (details, boards, access) = futures::join!(details, boards, access);
            _ = view.update(cx, |view, cx| {
                let Some(management) = view
                    .desktop
                    .management
                    .as_mut()
                    .filter(|management| management.id == id)
                else {
                    return;
                };
                management.request = None;
                if !matches!(view.page, Page::ManageWorkspace) {
                    return;
                }
                // Leaving a closed workspace can deny details while the refreshed board list succeeds.
                if matches!(details, Err(EditError::SessionRejected))
                    || matches!(boards, Err(EditError::SessionRejected))
                    || matches!(access, Err(EditError::SessionRejected))
                {
                    cx.emit(WorkspaceEvent::SessionRejected);
                    return;
                }
                let details = boards.and_then(|boards| {
                    view.boards = boards;
                    view.navigation.update(cx, |navigation, cx| {
                        navigation.refresh_workspace_boards(&view.boards, cx);
                    });
                    details
                });
                if view.desktop.tab == WorkspaceTab::Collaborators
                    && details
                        .as_ref()
                        .ok()
                        .and_then(|details| details.collaborators.as_ref())
                        .is_none()
                {
                    view.desktop.tab = WorkspaceTab::Content;
                }
                management.access = details.is_ok().then(|| access.ok()).flatten();
                management.details = Some(details);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn manage_workspace(
        &mut self,
        workspace: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.page, Page::Loading) && self.destination.is_none() {
            self.generation += 1;
            self.requests.clear();
            self.pending = false;
        }
        if self.is_busy(cx) {
            return;
        }
        self.navigation.update(cx, |navigation, cx| {
            navigation.show_workspace(workspace, window, cx)
        });
        if !matches!(self.page, Page::ManageWorkspace)
            || self.desktop.management.as_ref().map(|page| page.id) != Some(workspace)
        {
            self.desktop.management = Some(WorkspaceManagement {
                id: workspace,
                details: None,
                access: None,
                request: None,
            });
            self.desktop.tab = WorkspaceTab::Content;
            self.desktop.filters_visible = false;
            self.desktop.filter.update(cx, |filter, cx| {
                filter.set_selected_value(&AssetFilter::All, window, cx);
            });
            self.desktop
                .query
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.desktop.scroll.set_offset(Default::default());
        }
        self.page = Page::ManageWorkspace;
        cx.emit(WorkspaceEvent::WorkspaceOpened(workspace));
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
        self.desktop.management = None;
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
                    .when(
                        self.home.as_ref().is_some_and(|home| home.can_create_board),
                        |r| {
                            r.child(
                                Button::new("directory-add-workspace")
                                    .label("Add workspace")
                                    .on_click(cx.listener(|v, _, w, cx| {
                                        v.edit_workspace(WorkspaceAction::Create, w, cx)
                                    })),
                            )
                        },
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
        let management = self.desktop.management.as_ref();
        let workspace = management.map(|page| page.id);
        let details = management.and_then(|page| page.details.as_ref());
        let loaded = details.and_then(|details| details.as_ref().ok());
        let collaborators = loaded.and_then(|details| details.collaborators.as_deref());
        let title = workspace
            .and_then(|workspace| {
                self.home
                    .as_ref()?
                    .workspaces
                    .iter()
                    .find(|entry| entry.id == workspace)
            })
            .map_or("Workspace", |entry| entry.name.as_str());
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
                .into_iter()
                .filter(|(tab, _)| *tab != WorkspaceTab::Collaborators || collaborators.is_some())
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
            WorkspaceTab::Content => self.workspace_assets(
                workspace.zip(loaded.map(|details| details.assets.as_slice())),
                cx,
            ),
            WorkspaceTab::Recents => self.workspace_recents(workspace, cx),
            WorkspaceTab::Collaborators => self.workspace_collaborators(collaborators, cx),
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
                            .when_some(management.filter(|_| loaded.is_some()), |hero, page| {
                                hero.child(self.workspace_actions(
                                    page.id,
                                    page.access.as_ref(),
                                    cx,
                                ))
                            }),
                    )
                    .child(div().mt_3().mb_4().child(tabs))
                    .children(self.workspace_status(cx))
                    .children(self.workspace_details_status(details, cx))
                    .child(panel),
            )
    }

    fn workspace_details_status(
        &self,
        details: Option<&Result<WorkspaceDetails, EditError>>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        match details {
            Some(Ok(_)) => None,
            Some(Err(error)) => Some(
                div()
                    .id("workspace-details-error")
                    .role(Role::Status)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pb_3()
                    .child(format!(
                        "Could not load workspace details. {}",
                        home::reason(error)
                    ))
                    .child(
                        Button::new("refresh-workspace-details")
                            .small()
                            .label("Refresh workspace")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.load_workspace_catalogue(cx);
                            })),
                    ),
            ),
            None if self.desktop.tab == WorkspaceTab::Content => Some(
                div()
                    .id("workspace-details-loading")
                    .role(Role::Status)
                    .pb_3()
                    .child("Loading workspace details…"),
            ),
            None => None,
        }
    }

    fn workspace_assets(
        &self,
        loaded: Option<(Uuid, &[WorkspaceAsset])>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.desktop.query.read(cx).value().trim().to_lowercase();
        let filter = self
            .desktop
            .filter
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(AssetFilter::All);
        let mut rows = Vec::new();
        if let Some((workspace, assets)) = loaded {
            let catalogue: HashMap<_, _> = self
                .boards
                .iter()
                .filter(|board| board.workspace_id == workspace)
                .map(|board| (board.id, board))
                .collect();
            rows.extend(assets.iter().filter_map(|asset| {
                let board = catalogue.get(&asset.board_id).copied()?;
                (filter.matches(asset) && board.name.to_lowercase().contains(&query))
                    .then_some((board, asset))
            }));
        }
        let empty = loaded.is_some() && rows.is_empty();
        let date_format = self.session.user_presentation().date_format;
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let table_row = || div().flex().items_center().min_h(px(40.));
        let field = |width: f32| div().w(relative(width)).min_w_0().px_2();
        let columns = [
            (0.54, "Asset name"),
            (0.11, "Creator"),
            (0.12, "Creation date"),
            (0.125, "Last modified"),
            (0.105, "Folder"),
        ];
        let header = table_row()
            .font_weight(FontWeight::SEMIBOLD)
            .children(columns.map(|(width, label)| field(width).child(label)));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div().w(px(164.)).child(
                            Input::new(&self.desktop.query)
                                .id("workspace-asset-search")
                                .small()
                                .prefix(Icon::new(IconName::Search).text_color(muted).small())
                                .cleanable(true)
                                .aria_label("Search assets"),
                        ),
                    )
                    .child(
                        Button::new("workspace-asset-filters")
                            .ghost()
                            .label("Filters")
                            .aria_expanded(self.desktop.filters_visible)
                            .selected(self.desktop.filters_visible || filter != AssetFilter::All)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.desktop.filters_visible = !view.desktop.filters_visible;
                                cx.notify();
                            })),
                    )
                    .when(self.desktop.filters_visible, |toolbar| {
                        toolbar.child(
                            div().w(px(135.)).child(
                                Select::new(&self.desktop.filter)
                                    .id("workspace-asset-filter")
                                    .accessibility_label("Filter assets")
                                    .small(),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .id("workspace-assets-scroll")
                    .role(Role::Table)
                    .aria_label("Workspace assets")
                    .border_1()
                    .border_color(border)
                    .rounded_lg()
                    .overflow_x_scroll()
                    .child(div().min_w(px(780.)).text_sm().child(header).children(
                        rows.into_iter().map(|(board, asset)| {
                            table_row()
                                .border_t_1()
                                .border_color(border)
                                .child(
                                    field(columns[0].0)
                                        .px_1()
                                        .py_1()
                                        .child(self.asset_button(board, "workspace-asset", cx))
                                        .when(asset.is_template, |cell| {
                                            cell.child(
                                                div()
                                                    .px_2()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child("Template"),
                                            )
                                        }),
                                )
                                .children(
                                    [
                                        asset.creator.as_deref().unwrap_or("—").to_owned(),
                                        workspace_date(asset.created_at.as_deref(), date_format),
                                        workspace_date(asset.modified_at.as_deref(), date_format),
                                        asset.folder.as_deref().unwrap_or("—").to_owned(),
                                    ]
                                    .into_iter()
                                    .zip(&columns[1..])
                                    .map(|(text, (width, _))| field(*width).py_2().child(text)),
                                )
                        }),
                    )),
            )
            .children(empty.then_some("No matching assets."))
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

    fn workspace_collaborators(
        &self,
        collaborators: Option<&[WorkspaceCollaborator]>,
        cx: &App,
    ) -> AnyElement {
        let collaborators = collaborators.unwrap_or_default();
        let border = cx.theme().border;
        let field = || div().flex_1().min_w_0().px_3().py_2();
        let row = || div().flex().items_center().text_sm();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Users"))
            .child(
                div()
                    .id("workspace-collaborators-scroll")
                    .role(Role::Table)
                    .aria_label("Workspace collaborators")
                    .test_support()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .min_w(px(420.))
                            .child(
                                row().font_weight(FontWeight::SEMIBOLD).children(
                                    ["Name & title", "Email", "Workspace role"]
                                        .map(|label| field().child(label)),
                                ),
                            )
                            .children(collaborators.iter().map(|person| {
                                row()
                                    .border_t_1()
                                    .border_color(border)
                                    .child(field().child(person.name.clone()).when_some(
                                        person.title.clone(),
                                        |cell, title| {
                                            cell.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(title),
                                            )
                                        },
                                    ))
                                    .child(
                                        field().child(
                                            person.email.as_deref().unwrap_or("—").to_owned(),
                                        ),
                                    )
                                    .child(field().child(if person.owner {
                                        "Owner"
                                    } else {
                                        "Member"
                                    }))
                            })),
                    ),
            )
            .children(
                collaborators
                    .is_empty()
                    .then_some("No workspace members yet."),
            )
            .into_any_element()
    }

    fn is_favorite(&self, id: Uuid) -> bool {
        self.home
            .as_ref()
            .is_some_and(|home| home.favorites.iter().any(|board| board.board_id == id))
    }

    fn asset_button(
        &self,
        board: &BoardRecord,
        scope: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        let id = board.id;
        Button::new(SharedString::from(format!("{scope}-{id}")))
            .ghost()
            .when(scope == "workspace-asset", |button| button.small())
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
                view.navigate(Some(BoardDestination::board(id)), window, cx);
            }))
    }
}

fn workspace_date(timestamp: Option<&str>, format: UserDateFormat) -> String {
    let Some(date) = timestamp.and_then(|timestamp| timestamp.get(..10)) else {
        return "—".into();
    };
    if format == UserDateFormat::DayFirst {
        let (year, _) = date.split_once('-').unwrap_or((date, ""));
        format!(
            "{} {year}",
            crate::groups::date_caption(date, false, format)
        )
    } else {
        crate::groups::date_caption(date, true, format)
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
