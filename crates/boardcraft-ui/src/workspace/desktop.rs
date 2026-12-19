//! The desktop presentation shared by the native window and browser.
use super::*;
use boardcraft_mobile_edit_client::{
    HomeWorkspace, UserDateFormat, WorkspaceAsset, WorkspaceCollaborator,
};
use gpui_kit::{
    Anchor, AnyElement, ListSizingBehavior, Pixels, ScrollHandle, Size, TestSupportExt, WeakEntity,
    assets::IconName,
    base::Selectable,
    canvas,
    component::{
        Icon, IndexPath, VirtualListScrollHandle,
        popover::Popover,
        select::{Select, SelectEvent, SelectItem, SelectState},
        v_virtual_list,
    },
    prelude::FluentBuilder,
    relative, rgb, size,
};
use std::{cell::Cell, collections::HashMap, time::Duration};

#[derive(Clone, Copy)]
enum DirectoryRowKind {
    Gap,
    Header,
    Search,
    Status,
    Note(&'static str),
    CardsLine { start: usize, end: usize },
}

#[derive(Clone, Copy)]
enum ManageNote {
    NoRecent,
    LoadingRecent,
    HomeMessage,
    NoAssets,
    NoCollaborators,
}

#[derive(Clone, Copy)]
enum ManageRow {
    Header,
    Gap,
    AssetToolbar,
    AssetHeader,
    Asset(usize),
    Recent(usize),
    CollabHeading,
    CollabHeader,
    Collab(usize),
    Note(ManageNote),
    Footer,
}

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
    /// The top-bar Boardcraft server entry. Only native desktop hosts show it
    /// and handle the resulting `WorkspaceEvent::ChangeServer`.
    pub(super) server_open: bool,
    pub(super) server_error: String,
    server_input: Entity<InputState>,
    catalogue_loading: bool,
    catalogue_message: String,
    query: Entity<InputState>,
    tab: WorkspaceTab,
    management: Option<WorkspaceManagement>,
    filter: Entity<SelectState<Vec<AssetFilter>>>,
    filters_visible: bool,
    scroll: VirtualListScrollHandle,
    assets_scroll: ScrollHandle,
    collaborators_scroll: ScrollHandle,
    manage_header_height: Option<f32>,
    frame_rate: Option<Entity<FrameRate>>,
}

impl Desktop {
    pub(super) fn new(
        presentation: UiPresentation,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let server_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://192.168.1.20:5085"));
        cx.subscribe_in(
            &server_input,
            window,
            |view, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => view.submit_server(window, cx),
                InputEvent::Change => {
                    if !view.desktop.server_error.is_empty() {
                        view.desktop.server_error.clear();
                        cx.notify();
                    }
                }
                _ => {}
            },
        )
        .detach();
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
            server_open: false,
            server_error: String::new(),
            server_input,
            catalogue_loading: false,
            catalogue_message: String::new(),
            query,
            tab: WorkspaceTab::default(),
            management: None,
            filter,
            filters_visible: false,
            scroll: VirtualListScrollHandle::new(),
            assets_scroll: ScrollHandle::new(),
            collaborators_scroll: ScrollHandle::new(),
            manage_header_height: None,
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
        let unread = self.inbox.as_ref().map_or_else(
            || self.home.as_ref().map_or(0, |home| home.unread),
            |inbox| inbox.unread,
        );
        let working_status = self
            .settings
            .personal
            .user
            .as_ref()
            .map(|user| crate::settings::personal::status_name(&user.effective_working_status));
        let show_working_status =
            working_status.is_some() && window.viewport_size().width > px(700.);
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
                            .child(picture.unwrap_or_else(|| {
                                div().child(home::initials(self.account_name()))
                            })),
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
        let server_trigger = (self.services.can_change_server() && !narrow).then(|| {
            let label = self.services.server_label();
            let weak = cx.weak_entity();
            let content = cx.weak_entity();
            Popover::new("desktop-server-menu")
                .anchor(Anchor::TopLeft)
                .offset(px(8.))
                .open(self.desktop.server_open)
                .on_open_change(move |open, window, cx| {
                    _ = weak.update(cx, |view, cx| {
                        view.desktop.server_open = *open;
                        if *open {
                            view.prepare_server_input(window, cx);
                        }
                        cx.notify();
                    });
                })
                .trigger(
                    Button::new("desktop-server")
                        .ghost()
                        .small()
                        .flex_shrink_0()
                        .icon(IconName::Globe)
                        .accessibility_label(format!("Boardcraft server {label}"))
                        .child(div().max_w(px(168.)).truncate().child(label.clone())),
                )
                .content(move |_, window, cx| {
                    let Some(view) = content.upgrade() else {
                        return div().into_any_element();
                    };
                    let _ = window;
                    view.update(cx, |view, cx| view.server_popover(cx).into_any_element())
                })
        });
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap_2()
                    .child(Icon::new(IconName::Box).text_color(cx.theme().primary))
                    .children(server_trigger),
            )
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
                    .child(popup)
                    .children(show_working_status.then(|| {
                        let label = working_status.unwrap_or("In the office");
                        Button::new("desktop-working-status")
                            .ghost()
                            .small()
                            .flex_shrink_0()
                            .max_w(px(130.))
                            .px(px(2.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .accessibility_label(format!("Working status: {label}"))
                            .child(div().truncate().child(label))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.open_desktop_settings(
                                    SettingsSection::WorkingStatus,
                                    window,
                                    cx,
                                );
                            }))
                    })),
            )
    }

    /// Fill the connection entry from the accepted server origin whenever the
    /// top-bar popover is opened. The field is the only editor of this origin.
    pub(super) fn prepare_server_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = self.services.server_label();
        let value = format!("http://{label}");
        if self.desktop.server_input.read(cx).value().to_string() != value {
            self.desktop
                .server_input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.desktop.server_error.clear();
    }

    /// Validate the typed origin with the same client parser Android uses and
    /// let the native shell reconnect. Invalid text stays in the popover.
    pub(super) fn submit_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.desktop.server_input.read(cx).value().to_string();
        match ServerAddress::parse_input(&value) {
            Ok(address) => {
                self.desktop.server_error.clear();
                self.desktop.server_open = false;
                if address.origin() != format!("http://{}", self.services.server_label()) {
                    cx.emit(WorkspaceEvent::ChangeServer(address));
                }
                let _ = window;
                cx.notify();
            }
            Err(message) => {
                self.desktop.server_error = message.to_owned();
                cx.notify();
            }
        }
    }

    fn server_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let connect = Button::new("desktop-server-connect")
            .primary()
            .small()
            .label("Connect")
            .on_click(cx.listener(|view, _, window, cx| view.submit_server(window, cx)));
        let cancel = Button::new("desktop-server-cancel")
            .small()
            .label("Cancel")
            .on_click(cx.listener(|view, _, _, cx| {
                view.desktop.server_open = false;
                view.desktop.server_error.clear();
                cx.notify();
            }));
        div()
            .id("desktop-server-menu-content")
            .w(px(360.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Boardcraft server URL"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Connect this computer to a Boardcraft server. Changing server signs out of this connection and reloads the workspace."),
            )
            .child(
                Input::new(&self.desktop.server_input)
                    .id("desktop-server-url")
                    .small(),
            )
            .children((!self.desktop.server_error.is_empty()).then(|| {
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(self.desktop.server_error.clone())
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(cancel)
                    .child(connect),
            )
    }

    /// Commands from the reference Windows title-bar menu. The return value is
    /// false when the shared application did not consume the command (so the
    /// native shell may navigate its own board history for Back/Forward).
    pub fn desktop_menu(
        &mut self,
        action: DesktopMenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            DesktopMenuAction::Back => self.back(window, cx),
            DesktopMenuAction::Forward => false,
            DesktopMenuAction::Refresh => {
                self.refresh(window, cx);
                true
            }
            DesktopMenuAction::Home => {
                if self.is_busy(cx) {
                    return false;
                }
                self.navigate(None, window, cx);
                true
            }
            DesktopMenuAction::Workspaces => {
                if self.is_busy(cx) {
                    return false;
                }
                self.browse_workspaces(window, cx);
                true
            }
            DesktopMenuAction::Search => {
                if self.is_busy(cx) {
                    return false;
                }
                self.open_global_search(SearchMode::Classic, None, window, cx);
                true
            }
            DesktopMenuAction::CopyLink => {
                let Some(destination) = self.destination else {
                    return false;
                };
                let link = self.services.board_link(destination.board_id);
                let copied = self.session.copy_text_to_clipboard(link, cx);
                cx.spawn(async move |_, _| {
                    copied.await;
                })
                .detach();
                true
            }
            DesktopMenuAction::ConnectionSettings => {
                if !self.services.can_change_server() {
                    return false;
                }
                self.desktop.server_open = true;
                self.prepare_server_input(window, cx);
                cx.notify();
                true
            }
        }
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let query = self.desktop.query.read(cx).value().trim().to_lowercase();
        let bounds_width = f32::from(self.desktop.scroll.bounds().size.width);
        let mut content_width = if bounds_width > 80. {
            bounds_width - 80.
        } else {
            0.
        };
        if content_width <= 0. {
            content_width = (f32::from(window.viewport_size().width) - 80.).max(80.);
            cx.notify();
        }
        let workspaces: Vec<&HomeWorkspace> = self
            .home
            .as_ref()
            .map(|home| {
                home.workspaces
                    .iter()
                    .filter(|workspace| workspace.name.to_lowercase().contains(&query))
                    .collect()
            })
            .unwrap_or_default();
        let mut rows: Vec<(DirectoryRowKind, f32)> = Vec::new();
        rows.push((DirectoryRowKind::Gap, 40.));
        rows.push((DirectoryRowKind::Header, 55.));
        rows.push((DirectoryRowKind::Search, 48.));
        if !self.desktop.catalogue_message.is_empty() {
            rows.push((DirectoryRowKind::Status, 38.));
        }
        if self.home.is_some() {
            if workspaces.is_empty() {
                rows.push((DirectoryRowKind::Note("No matching workspaces."), 26.));
            } else {
                let card_width = 240.;
                let per_line =
                    (((content_width + 12.) / (card_width + 12.)).floor() as usize).max(1);
                let mut start = 0usize;
                while start < workspaces.len() {
                    let end = (start + per_line).min(workspaces.len());
                    let gap = if end < workspaces.len() { 12. } else { 0. };
                    rows.push((DirectoryRowKind::CardsLine { start, end }, 32. + gap));
                    start = end;
                }
            }
        } else if self.desktop.catalogue_loading {
            rows.push((DirectoryRowKind::Note("Loading workspaces…"), 26.));
        }
        rows.push((DirectoryRowKind::Gap, 40.));
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            rows.iter()
                .map(|(_, height)| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let kinds: Rc<Vec<DirectoryRowKind>> =
            Rc::new(rows.iter().map(|(kind, _)| *kind).collect());
        let list = v_virtual_list(
            cx.entity(),
            "workspace-directory-list",
            sizes,
            move |this, visible, _window, cx| {
                let query = this.desktop.query.read(cx).value().trim().to_lowercase();
                let workspaces: Vec<&HomeWorkspace> = this
                    .home
                    .as_ref()
                    .map(|home| {
                        home.workspaces
                            .iter()
                            .filter(|workspace| workspace.name.to_lowercase().contains(&query))
                            .collect()
                    })
                    .unwrap_or_default();
                visible
                    .filter_map(|index| {
                        let kind = *kinds.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let gap = match kind {
                            DirectoryRowKind::CardsLine { .. } => f32::from(height) - 32.,
                            _ => 0.,
                        };
                        let content: AnyElement = match kind {
                            DirectoryRowKind::Gap => div().into_any_element(),
                            DirectoryRowKind::Header => {
                                let can_create =
                                    this.home.as_ref().is_some_and(|home| home.can_create_board);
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
                                    .when(can_create, |row| {
                                        row.child(
                                            Button::new("directory-add-workspace")
                                                .label("Add workspace")
                                                .on_click(cx.listener(|v, _, w, cx| {
                                                    v.edit_workspace(WorkspaceAction::Create, w, cx)
                                                })),
                                        )
                                    })
                                    .into_any_element()
                            }
                            DirectoryRowKind::Search => div()
                                .w(px(320.))
                                .mb_4()
                                .child(
                                    Input::new(&this.desktop.query).aria_label("Search workspaces"),
                                )
                                .into_any_element(),
                            DirectoryRowKind::Status => {
                                div().children(this.workspace_status(cx)).into_any_element()
                            }
                            DirectoryRowKind::Note(text) => div().child(text).into_any_element(),
                            DirectoryRowKind::CardsLine { start, end } => div()
                                .flex()
                                .gap_3()
                                .w_full()
                                .children(workspaces[start..end].iter().map(|workspace| {
                                    let id = workspace.id;
                                    Button::new(SharedString::from(format!(
                                        "directory-workspace-{id}"
                                    )))
                                    .outline()
                                    .w(px(240.))
                                    .justify_start()
                                    .child(workspace_badge(&workspace.name, false))
                                    .child(workspace.name.clone())
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.manage_workspace(id, window, cx)
                                    }))
                                }))
                                .into_any_element(),
                        };
                        Some(
                            div()
                                .w_full()
                                .h(height)
                                .pb(px(gap))
                                .child(content)
                                .into_any_element(),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.desktop.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full()
        .px(px(40.));
        div()
            .id("desktop-workspace-directory")
            .flex_1()
            .min_h_0()
            .child(list)
    }

    fn visible_asset_rows<'a>(
        &'a self,
        workspace: Uuid,
        assets: &'a [WorkspaceAsset],
        query: &str,
        filter: AssetFilter,
    ) -> Vec<(&'a BoardRecord, &'a WorkspaceAsset)> {
        let catalogue: HashMap<_, _> = self
            .boards
            .iter()
            .filter(|board| board.workspace_id == workspace)
            .map(|board| (board.id, board))
            .collect();
        assets
            .iter()
            .filter_map(|asset| {
                let board = catalogue.get(&asset.board_id).copied()?;
                (filter.matches(asset) && board.name.to_lowercase().contains(query))
                    .then_some((board, asset))
            })
            .collect()
    }

    fn recent_workspace_boards(&self, workspace: Option<Uuid>) -> Vec<&BoardRecord> {
        let Some(home) = &self.home else {
            return Vec::new();
        };
        home.recent
            .iter()
            .filter_map(|row| {
                self.boards
                    .iter()
                    .find(|board| board.id == row.board_id && Some(board.workspace_id) == workspace)
            })
            .collect()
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
        let cover = (window.viewport_size().height * 0.18).clamp(px(124.), px(205.));
        let inset = (window.viewport_size().width * 0.04).clamp(px(20.), px(64.));
        let bounds_width = f32::from(self.desktop.scroll.bounds().size.width);
        let mut content_width = if bounds_width > 0. { bounds_width } else { 0. };
        if content_width <= 0. {
            content_width = f32::from(window.viewport_size().width);
            cx.notify();
        }
        let panel_width = (content_width - 2. * f32::from(inset)).max(80.);
        let assets_table_width = (panel_width - 2.).max(780.);
        let collab_table_width = panel_width.max(420.);
        let header_height = self
            .desktop
            .manage_header_height
            .unwrap_or(f32::from(cover) + 500.);
        let mut rows: Vec<(ManageRow, f32)> = vec![(ManageRow::Header, header_height)];
        match self.desktop.tab {
            WorkspaceTab::Content => {
                let query = self.desktop.query.read(cx).value().trim().to_lowercase();
                let filter = self
                    .desktop
                    .filter
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or(AssetFilter::All);
                let asset_rows = match (workspace, loaded) {
                    (Some(workspace), Some(details)) => {
                        self.visible_asset_rows(workspace, &details.assets, &query, filter)
                    }
                    _ => Vec::new(),
                };
                let filters = 20. + desktop_text_width(window, "Filters", 14., FontWeight::NORMAL);
                let mut toolbar = vec![(164f32, 24f32), (filters, 32.)];
                if self.desktop.filters_visible {
                    toolbar.push((135., 24.));
                }
                rows.push((ManageRow::Gap, 12.));
                rows.push((
                    ManageRow::AssetToolbar,
                    desktop_flow_height(&toolbar, panel_width, 10.),
                ));
                rows.push((ManageRow::Gap, 12.));
                rows.push((ManageRow::AssetHeader, 41.));
                let date_format = self.session.user_presentation().date_format;
                for (index, (_, asset)) in asset_rows.iter().enumerate() {
                    let mut height =
                        manage_asset_row_height(window, assets_table_width, asset, date_format);
                    if index + 1 == asset_rows.len() {
                        height += 1.;
                    }
                    rows.push((ManageRow::Asset(index), height));
                }
                if loaded.is_some() && asset_rows.is_empty() {
                    rows.push((ManageRow::Gap, 12.));
                    rows.push((
                        ManageRow::Note(ManageNote::NoAssets),
                        desktop_text_lines(
                            window,
                            "No matching assets.",
                            16.,
                            FontWeight::NORMAL,
                            panel_width,
                            None,
                        ) as f32
                            * 26.,
                    ));
                }
            }
            WorkspaceTab::Recents => {
                let recent = self.recent_workspace_boards(workspace);
                if self.home.is_some() {
                    if recent.is_empty() {
                        rows.push((
                            ManageRow::Note(ManageNote::NoRecent),
                            desktop_text_lines(
                                window,
                                "No recently visited boards in this workspace.",
                                16.,
                                FontWeight::NORMAL,
                                panel_width,
                                None,
                            ) as f32
                                * 26.,
                        ));
                    } else {
                        for index in 0..recent.len() {
                            rows.push((ManageRow::Recent(index), 49.));
                        }
                    }
                } else if self.desktop.catalogue_loading {
                    rows.push((ManageRow::Note(ManageNote::LoadingRecent), 26.));
                }
                if !self.home_message.is_empty() {
                    rows.push((
                        ManageRow::Note(ManageNote::HomeMessage),
                        desktop_text_lines(
                            window,
                            &self.home_message,
                            16.,
                            FontWeight::NORMAL,
                            panel_width,
                            None,
                        ) as f32
                            * 26.,
                    ));
                }
            }
            WorkspaceTab::Collaborators => {
                rows.push((ManageRow::CollabHeading, 26.));
                rows.push((ManageRow::Gap, 8.));
                rows.push((ManageRow::CollabHeader, 39.));
                let collaborators = collaborators.unwrap_or_default();
                for (index, person) in collaborators.iter().enumerate() {
                    rows.push((
                        ManageRow::Collab(index),
                        manage_collab_row_height(window, collab_table_width, person),
                    ));
                }
                if collaborators.is_empty() {
                    rows.push((ManageRow::Gap, 8.));
                    rows.push((
                        ManageRow::Note(ManageNote::NoCollaborators),
                        desktop_text_lines(
                            window,
                            "No workspace members yet.",
                            16.,
                            FontWeight::NORMAL,
                            panel_width,
                            None,
                        ) as f32
                            * 26.,
                    ));
                }
            }
        }
        rows.push((ManageRow::Footer, 40.));
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            rows.iter()
                .map(|(_, height)| size(px(0.), px(*height)))
                .collect(),
        );
        let row_sizes = sizes.clone();
        let kinds: Rc<Vec<ManageRow>> = Rc::new(rows.iter().map(|(kind, _)| *kind).collect());
        let list = v_virtual_list(
            cx.entity(),
            "manage-workspace-list",
            sizes,
            move |this, visible, window, cx| {
                let viewport = window.viewport_size();
                visible
                    .filter_map(|index| {
                        let kind = *kinds.get(index)?;
                        let height = row_sizes.get(index)?.height;
                        let content: AnyElement = match kind {
                            ManageRow::Gap | ManageRow::Footer => div().into_any_element(),
                            ManageRow::Header => {
                                let management = this.desktop.management.as_ref();
                                let workspace = management.map(|page| page.id);
                                let details = management.and_then(|page| page.details.as_ref());
                                let loaded = details.and_then(|details| details.as_ref().ok());
                                let collaborators =
                                    loaded.and_then(|details| details.collaborators.as_deref());
                                let title = workspace
                                    .and_then(|workspace| {
                                        this.home
                                            .as_ref()?
                                            .workspaces
                                            .iter()
                                            .find(|entry| entry.id == workspace)
                                    })
                                    .map_or("Workspace", |entry| entry.name.as_str());
                                let cover = (viewport.height * 0.18).clamp(px(124.), px(205.));
                                let inset = (viewport.width * 0.04).clamp(px(20.), px(64.));
                                let title_size = (viewport.width * 0.021).clamp(px(21.), px(34.));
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
                                        .filter(|(tab, _)| {
                                            *tab != WorkspaceTab::Collaborators
                                                || collaborators.is_some()
                                        })
                                        .map(
                                            |(tab, label)| {
                                                let selected = this.desktop.tab == tab;
                                                div()
                                                    .border_b_2()
                                                    .border_color(if selected {
                                                        cx.theme().primary
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "workspace-tab-{label}"
                                                        )))
                                                        .ghost()
                                                        .label(label)
                                                        .selected(selected)
                                                        .h(px(42.))
                                                        .px_4()
                                                        .on_click(cx.listener(
                                                            move |view, _, _, cx| {
                                                                view.desktop.tab = tab;
                                                                cx.notify();
                                                            },
                                                        )),
                                                    )
                                            },
                                        ),
                                    )
                                    .child(
                                        Button::new("workspace-permissions")
                                            .ghost()
                                            .label("Permissions")
                                            .disabled(true)
                                            .h(px(42.))
                                            .px_4(),
                                    );
                                let header = div()
                                    .w_full()
                                    .child(div().h(cover).bg(gpui_kit::white()))
                                    .child(
                                        div()
                                            .px(inset)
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
                                                            .child(div().mt(px(-18.)).child(
                                                                workspace_badge(title, true),
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_size(title_size)
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .child(title.to_owned()),
                                                            ),
                                                    )
                                                    .when_some(
                                                        management.filter(|_| loaded.is_some()),
                                                        |hero, page| {
                                                            hero.child(this.workspace_actions(
                                                                page.id,
                                                                page.access.as_ref(),
                                                                cx,
                                                            ))
                                                        },
                                                    ),
                                            )
                                            .child(div().mt_3().mb_4().child(tabs))
                                            .children(this.workspace_status(cx))
                                            .children(this.workspace_details_status(details, cx)),
                                    );
                                let weak = cx.weak_entity();
                                let measured = this.desktop.manage_header_height;
                                header
                                    .on_prepaint(move |bounds, _, cx| {
                                        let height = f32::from(bounds.size.height);
                                        if measured
                                            .is_none_or(|current| (current - height).abs() > 0.5)
                                        {
                                            let _ = weak.update(cx, |view, cx| {
                                                if view.desktop.manage_header_height.is_none_or(
                                                    |current| (current - height).abs() > 0.5,
                                                ) {
                                                    view.desktop.manage_header_height =
                                                        Some(height);
                                                    cx.notify();
                                                }
                                            });
                                        }
                                    })
                                    .into_any_element()
                            }
                            ManageRow::AssetToolbar => {
                                let muted = cx.theme().muted_foreground;
                                let filter = this
                                    .desktop
                                    .filter
                                    .read(cx)
                                    .selected_value()
                                    .copied()
                                    .unwrap_or(AssetFilter::All);
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div().w(px(164.)).child(
                                            Input::new(&this.desktop.query)
                                                .id("workspace-asset-search")
                                                .small()
                                                .prefix(
                                                    Icon::new(IconName::Search)
                                                        .text_color(muted)
                                                        .small(),
                                                )
                                                .cleanable(true)
                                                .aria_label("Search assets"),
                                        ),
                                    )
                                    .child(
                                        Button::new("workspace-asset-filters")
                                            .ghost()
                                            .label("Filters")
                                            .aria_expanded(this.desktop.filters_visible)
                                            .selected(
                                                this.desktop.filters_visible
                                                    || filter != AssetFilter::All,
                                            )
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                view.desktop.filters_visible =
                                                    !view.desktop.filters_visible;
                                                cx.notify();
                                            })),
                                    )
                                    .when(this.desktop.filters_visible, |toolbar| {
                                        toolbar.child(
                                            div().w(px(135.)).child(
                                                Select::new(&this.desktop.filter)
                                                    .id("workspace-asset-filter")
                                                    .accessibility_label("Filter assets")
                                                    .small(),
                                            ),
                                        )
                                    })
                                    .into_any_element()
                            }
                            ManageRow::AssetHeader => {
                                let border = cx.theme().border;
                                let columns = [
                                    (0.54, "Asset name"),
                                    (0.11, "Creator"),
                                    (0.12, "Creation date"),
                                    (0.125, "Last modified"),
                                    (0.105, "Folder"),
                                ];
                                let header = div()
                                    .flex()
                                    .items_center()
                                    .min_h(px(40.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .children(columns.map(|(width, label)| {
                                        div().w(relative(width)).min_w_0().px_2().child(label)
                                    }));
                                div()
                                    .id("workspace-assets-scroll")
                                    .role(Role::Table)
                                    .aria_label("Workspace assets")
                                    .test_support()
                                    .w_full()
                                    .border_t_1()
                                    .border_l_1()
                                    .border_r_1()
                                    .border_color(border)
                                    .overflow_x_scroll()
                                    .track_scroll(&this.desktop.assets_scroll)
                                    .child(div().min_w(px(780.)).text_sm().child(header))
                                    .into_any_element()
                            }
                            ManageRow::Asset(index) => {
                                let query =
                                    this.desktop.query.read(cx).value().trim().to_lowercase();
                                let filter = this
                                    .desktop
                                    .filter
                                    .read(cx)
                                    .selected_value()
                                    .copied()
                                    .unwrap_or(AssetFilter::All);
                                let workspace =
                                    this.desktop.management.as_ref().map(|page| page.id);
                                let details = this
                                    .desktop
                                    .management
                                    .as_ref()
                                    .and_then(|page| page.details.as_ref())
                                    .and_then(|details| details.as_ref().ok());
                                let Some((workspace, details)) = workspace.zip(details) else {
                                    return Some(div().into_any_element());
                                };
                                let asset_rows = this.visible_asset_rows(
                                    workspace,
                                    &details.assets,
                                    &query,
                                    filter,
                                );
                                let Some((board, asset)) = asset_rows.get(index).copied() else {
                                    return Some(div().into_any_element());
                                };
                                let date_format = this.session.user_presentation().date_format;
                                let border = cx.theme().border;
                                let muted = cx.theme().muted_foreground;
                                let columns = [
                                    (0.54, "Asset name"),
                                    (0.11, "Creator"),
                                    (0.12, "Creation date"),
                                    (0.125, "Last modified"),
                                    (0.105, "Folder"),
                                ];
                                let mut row = div()
                                    .flex()
                                    .items_center()
                                    .min_h(px(40.))
                                    .border_t_1()
                                    .border_color(border)
                                    .child(
                                        div()
                                            .w(relative(columns[0].0))
                                            .min_w_0()
                                            .px_1()
                                            .py_1()
                                            .child(this.asset_button(board, "workspace-asset", cx))
                                            .when(asset.is_template, |cell| {
                                                cell.child(
                                                    div()
                                                        .px_2()
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .child("Template"),
                                                )
                                            }),
                                    );
                                row = row.children(
                                    [
                                        asset.creator.as_deref().unwrap_or("—").to_owned(),
                                        workspace_date(asset.created_at.as_deref(), date_format),
                                        workspace_date(asset.modified_at.as_deref(), date_format),
                                        asset.folder.as_deref().unwrap_or("—").to_owned(),
                                    ]
                                    .into_iter()
                                    .zip(&columns[1..])
                                    .map(
                                        |(text, (width, _))| {
                                            div()
                                                .w(relative(*width))
                                                .min_w_0()
                                                .px_2()
                                                .py_2()
                                                .child(text)
                                        },
                                    ),
                                );
                                let last = index + 1 == asset_rows.len();
                                div()
                                    .id(SharedString::from(format!(
                                        "workspace-asset-row-{}",
                                        board.id
                                    )))
                                    .w_full()
                                    .border_l_1()
                                    .border_r_1()
                                    .when(last, |row| row.border_b_1())
                                    .border_color(border)
                                    .overflow_x_scroll()
                                    .track_scroll(&this.desktop.assets_scroll)
                                    .child(div().min_w(px(780.)).text_sm().child(row))
                                    .into_any_element()
                            }
                            ManageRow::Recent(index) => {
                                let workspace =
                                    this.desktop.management.as_ref().map(|page| page.id);
                                let recent = this.recent_workspace_boards(workspace);
                                let Some(board) = recent.get(index).copied() else {
                                    return Some(div().into_any_element());
                                };
                                let id = board.id;
                                let favorite = this.is_favorite(id);
                                let border = cx.theme().border;
                                let name = board.name.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .py_2()
                                    .px_1()
                                    .border_b_1()
                                    .border_color(border)
                                    .child(this.asset_button(board, "workspace-recent", cx))
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "workspace-favorite-{id}"
                                        )))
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
                                            name
                                        ))
                                        .disabled(this.home_saving_favorite)
                                        .on_click(
                                            cx.listener(move |view, _, _, cx| {
                                                view.toggle_home_favorite(id, !favorite, cx)
                                            }),
                                        ),
                                    )
                                    .into_any_element()
                            }
                            ManageRow::CollabHeading => div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Users")
                                .into_any_element(),
                            ManageRow::CollabHeader => {
                                let field = || div().flex_1().min_w_0().px_3().py_2();
                                div()
                                    .id("workspace-collaborators-scroll")
                                    .role(Role::Table)
                                    .aria_label("Workspace collaborators")
                                    .test_support()
                                    .overflow_x_scroll()
                                    .track_scroll(&this.desktop.collaborators_scroll)
                                    .child(
                                        div().min_w(px(420.)).child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .children(
                                                    ["Name & title", "Email", "Workspace role"]
                                                        .map(|label| field().child(label)),
                                                ),
                                        ),
                                    )
                                    .into_any_element()
                            }
                            ManageRow::Collab(index) => {
                                let collaborators = this
                                    .desktop
                                    .management
                                    .as_ref()
                                    .and_then(|page| page.details.as_ref())
                                    .and_then(|details| details.as_ref().ok())
                                    .and_then(|details| details.collaborators.as_deref())
                                    .unwrap_or_default();
                                let Some(person) = collaborators.get(index) else {
                                    return Some(div().into_any_element());
                                };
                                let field = || div().flex_1().min_w_0().px_3().py_2();
                                let muted = cx.theme().muted_foreground;
                                let border = cx.theme().border;
                                let row =
                                    div()
                                        .flex()
                                        .items_center()
                                        .text_sm()
                                        .border_t_1()
                                        .border_color(border)
                                        .child(field().child(person.name.clone()).when_some(
                                            person.title.clone(),
                                            |cell, title| {
                                                cell.child(
                                                    div().text_xs().text_color(muted).child(title),
                                                )
                                            },
                                        ))
                                        .child(field().child(
                                            person.email.as_deref().unwrap_or("—").to_owned(),
                                        ))
                                        .child(field().child(if person.owner {
                                            "Owner"
                                        } else {
                                            "Member"
                                        }));
                                div()
                                    .id(SharedString::from(format!(
                                        "workspace-collaborator-row-{index}"
                                    )))
                                    .overflow_x_scroll()
                                    .track_scroll(&this.desktop.collaborators_scroll)
                                    .child(div().min_w(px(420.)).child(row))
                                    .into_any_element()
                            }
                            ManageRow::Note(note) => match note {
                                ManageNote::NoRecent => div()
                                    .child("No recently visited boards in this workspace.")
                                    .into_any_element(),
                                ManageNote::LoadingRecent => {
                                    div().child("Loading recent boards…").into_any_element()
                                }
                                ManageNote::HomeMessage => {
                                    div().child(this.home_message.clone()).into_any_element()
                                }
                                ManageNote::NoAssets => {
                                    div().child("No matching assets.").into_any_element()
                                }
                                ManageNote::NoCollaborators => {
                                    div().child("No workspace members yet.").into_any_element()
                                }
                            },
                        };
                        let content = if matches!(kind, ManageRow::Header) {
                            content
                        } else {
                            div().px(inset).w_full().child(content).into_any_element()
                        };
                        Some(div().w_full().h(height).child(content).into_any_element())
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.desktop.scroll)
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();
        div()
            .id("desktop-manage-workspace")
            .flex_1()
            .min_h_0()
            .child(list)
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

fn desktop_text_lines(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: FontWeight,
    width: f32,
    clamp: Option<usize>,
) -> usize {
    if text.is_empty() {
        return 1;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            Some(px(width.max(1.))),
            clamp,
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

fn desktop_text_width(window: &Window, text: &str, font_size: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut style = window.text_style().clone();
    style.font_size = px(font_size).into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(
                SharedString::from(text.to_owned()),
                px(font_size),
                &[run],
                None,
            )
            .width,
    )
}

fn desktop_flow_height(items: &[(f32, f32)], width: f32, gap: f32) -> f32 {
    let mut lines: Vec<f32> = Vec::new();
    let mut current_width = 0f32;
    let mut current_height = 0f32;
    let mut has_item = false;
    for (item_width, item_height) in items {
        if has_item && current_width + gap + item_width > width {
            lines.push(current_height);
            current_width = *item_width;
            current_height = *item_height;
        } else {
            if has_item {
                current_width += gap;
            }
            current_width += item_width;
            current_height = current_height.max(*item_height);
        }
        has_item = true;
    }
    if has_item {
        lines.push(current_height);
    }
    lines.iter().sum::<f32>() + gap * lines.len().saturating_sub(1) as f32
}

fn manage_asset_row_height(
    window: &Window,
    table_width: f32,
    asset: &WorkspaceAsset,
    date_format: UserDateFormat,
) -> f32 {
    let mut max_cell: f32 = 8. + 24. + if asset.is_template { 19. } else { 0. };
    let texts = [
        asset.creator.as_deref().unwrap_or("—").to_owned(),
        workspace_date(asset.created_at.as_deref(), date_format),
        workspace_date(asset.modified_at.as_deref(), date_format),
        asset.folder.as_deref().unwrap_or("—").to_owned(),
    ];
    for (text, width) in texts.iter().zip([0.11f32, 0.12, 0.125, 0.105]) {
        let cell_width = (table_width * width - 16.).max(20.);
        let lines = desktop_text_lines(window, text, 14., FontWeight::NORMAL, cell_width, None);
        max_cell = max_cell.max(lines as f32 * 23. + 16.);
    }
    max_cell.max(40.) + 1.
}

fn manage_collab_row_height(
    window: &Window,
    table_width: f32,
    person: &WorkspaceCollaborator,
) -> f32 {
    let text_width = (table_width / 3. - 24.).max(20.);
    let mut first = desktop_text_lines(
        window,
        &person.name,
        14.,
        FontWeight::NORMAL,
        text_width,
        None,
    ) as f32
        * 23.;
    if let Some(title) = &person.title {
        first += desktop_text_lines(window, title, 12., FontWeight::NORMAL, text_width, None)
            as f32
            * 19.;
    }
    let email = person.email.as_deref().unwrap_or("—");
    let email_height =
        desktop_text_lines(window, email, 14., FontWeight::NORMAL, text_width, None) as f32 * 23.;
    let role = if person.owner { "Owner" } else { "Member" };
    let role_height =
        desktop_text_lines(window, role, 14., FontWeight::NORMAL, text_width, None) as f32 * 23.;
    first.max(email_height).max(role_height) + 16. + 1.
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
