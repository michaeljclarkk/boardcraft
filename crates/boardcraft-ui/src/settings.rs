//! App Settings on mobile and the Profile modal on desktop. Both presentations
//! use the same profile, notification draft, and command handlers.
//!
//! Only destinations that work are rows: Profile, Account settings, Notification
//! Settings, Language and Theme. Privacy, Terms and Join Beta show their
//! unavailable labels and open the "Not configured" notice; nothing invents a
//! URL. Trash and Archive are not rows because those services are not
//! implemented.

use crate::home::{Palette, initials};
use boardcraft_client::{
    NotificationSettings, PersonalProfile, SaveNotificationSettings, StatusDefaultLabel,
    StatusDefaults, ThemeState,
};
use gpui_kit::{
    App, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Pixels, RenderOnce, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window,
    assets::IconName,
    base::{Disableable, FocusTrapElement},
    component::{
        ActiveTheme, Colorize, Placement, Sizable, Theme, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        switch::Switch,
    },
    div,
    prelude::FluentBuilder,
    px,
};
use std::rc::Rc;

pub(crate) mod personal;
use personal::{Field, Personal, PersonalEvent};
mod profile_title;
use profile_title::{ProfileTitle, ProfileTitleFocus};
pub(crate) use profile_title::{
    ProfileTitleEvent, ProfileTitleRequest, profile_title_input, profile_title_input_event,
};

/// The visible page inside App Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    #[default]
    Main,
    Profile,
    Schedule,
    WorkingStatus,
    Sessions,
    Account,
    Language,
    Cli,
    Notifications,
    Password,
    StatusDefaults,
}

/// Notification settings has two pages: the root toggles and the mobile
/// category list behind the gear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NotificationsPage {
    #[default]
    Root,
    Categories,
}

/// The retained notification-settings draft. It is compared against the accepted
/// record, so a rejected save keeps exactly what the reader typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NotificationDraft {
    pub email: String,
    pub push_enabled: bool,
    pub email_enabled: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
}

impl NotificationDraft {
    pub(crate) fn from_accepted(accepted: &NotificationSettings) -> Self {
        Self {
            email: accepted.email.clone().unwrap_or_default(),
            push_enabled: accepted.push_enabled,
            email_enabled: accepted.email_enabled,
            mentions: accepted.mentions,
            assignments: accepted.assignments,
            replies: accepted.replies,
            reactions: accepted.reactions,
            automations: accepted.automations,
        }
    }

    fn email_matches(&self, accepted: &NotificationSettings) -> bool {
        self.email.trim() == accepted.email.as_deref().unwrap_or("").trim()
    }

    pub(crate) fn dirty(&self, accepted: &NotificationSettings) -> bool {
        !self.email_matches(accepted)
            || self.push_enabled != accepted.push_enabled
            || self.email_enabled != accepted.email_enabled
            || self.mentions != accepted.mentions
            || self.assignments != accepted.assignments
            || self.replies != accepted.replies
            || self.reactions != accepted.reactions
            || self.automations != accepted.automations
    }

    pub(crate) fn save(&self, accepted: &NotificationSettings) -> SaveNotificationSettings {
        SaveNotificationSettings {
            expected_revision: accepted.revision,
            email: Some(self.email.trim().to_owned()).filter(|email| !email.is_empty()),
            push_enabled: self.push_enabled,
            email_enabled: self.email_enabled,
            mentions: self.mentions,
            assignments: self.assignments,
            replies: self.replies,
            reactions: self.reactions,
            automations: self.automations,
        }
    }
}

/// Everything the screen retains between visits. The draft survives leaving and
/// returning, like the product's process-local draft.
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub section: SettingsSection,
    pub personal: Personal,
    pub profile: Option<PersonalProfile>,
    pub profile_loading: bool,
    pub profile_message: String,
    pub my_teams: Vec<(uuid::Uuid, String, Option<String>)>,
    pub teams_message: String,
    pub profile_title: ProfileTitle,
    pub accepted: Option<NotificationSettings>,
    pub draft: NotificationDraft,
    pub notifications_loading: bool,
    pub saving: bool,
    pub notifications_message: String,
    pub advanced: bool,
    pub page: NotificationsPage,
    pub theme: Option<ThemeState>,
    pub theme_saving: bool,
    pub theme_message: String,
    pub status_defaults: Option<StatusDefaults>,
    pub status_default_inputs: Vec<Entity<InputState>>,
    pub status_defaults_loading: bool,
    pub status_defaults_saving: bool,
    pub status_defaults_message: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            section: SettingsSection::Main,
            personal: Personal::default(),
            profile: None,
            profile_loading: false,
            profile_message: String::new(),
            my_teams: Vec::new(),
            teams_message: String::new(),
            profile_title: ProfileTitle::default(),
            accepted: None,
            draft: NotificationDraft::default(),
            notifications_loading: false,
            saving: false,
            notifications_message: String::new(),
            advanced: false,
            page: NotificationsPage::Root,
            theme: None,
            theme_saving: false,
            theme_message: String::new(),
            status_defaults: None,
            status_default_inputs: Vec::new(),
            status_defaults_loading: false,
            status_defaults_saving: false,
            status_defaults_message: String::new(),
        }
    }
}

impl Settings {
    pub(crate) fn theme_label(&self) -> &'static str {
        crate::theme::choice_label(
            self.theme
                .as_ref()
                .map_or("system", |theme| theme.preference.as_str()),
        )
    }

    pub(crate) fn notifications_dirty(&self) -> bool {
        self.accepted
            .as_ref()
            .is_some_and(|accepted| self.draft.dirty(accepted))
            || self
                .personal
                .user
                .as_ref()
                .is_some_and(|u| u.notification_channels != self.personal.channels)
    }

    fn notifications_reload_label(&self) -> &'static str {
        if self.notifications_dirty() {
            "Discard edits and reload…"
        } else {
            "Reload preferences"
        }
    }

    pub(crate) fn accept_notifications(&mut self, accepted: NotificationSettings) {
        self.draft = NotificationDraft::from_accepted(&accepted);
        self.accepted = Some(accepted);
    }

    pub(crate) fn status_default_names(&self, cx: &App) -> Vec<String> {
        self.status_default_inputs
            .iter()
            .map(|input| input.read(cx).value().trim().to_owned())
            .collect()
    }

    pub(crate) fn status_defaults_dirty(&self, cx: &App) -> bool {
        let Some(accepted) = &self.status_defaults else {
            return false;
        };
        let names = self.status_default_names(cx);
        names.len() != accepted.labels.len()
            || names
                .iter()
                .zip(&accepted.labels)
                .any(|(name, label)| name != &label.name)
    }

    /// The accepted template's ids and colours with the visible names/order.
    pub(crate) fn status_default_labels(&self, cx: &App) -> Vec<StatusDefaultLabel> {
        let names = self.status_default_names(cx);
        let accepted = self.status_defaults.as_ref().map_or(&[][..], |d| &d.labels);
        names
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let template = accepted.get(index);
                StatusDefaultLabel {
                    id: template.map_or_else(|| format!("label-{index}"), |label| label.id.clone()),
                    name,
                    color: template.map_or_else(|| "#c4c4c4".into(), |label| label.color.clone()),
                }
            })
            .collect()
    }
}

/// What the screen asks its owner to do. Draft changes carry the whole draft, so
/// the owner never re-derives it from controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SettingsEvent {
    Back,
    Team(uuid::Uuid),
    RetryTeams,
    Teams,
    Administration,
    ApiKeys,
    LogOut,
    OpenProfile,
    OpenSchedule,
    OpenWorkingStatus,
    OpenSessions,
    Personal(PersonalEvent),
    OpenAccount,
    OpenLanguage,
    OpenCli,
    OpenNotifications,
    AllowDeviceNotifications,
    OpenPassword,
    OpenStatusDefaults,
    RetryProfile,
    RetryStatusDefaults,
    MoveStatusDefault { index: usize, delta: isize },
    SaveStatusDefaults,
    ProfileTitle(ProfileTitleEvent),
    RetryNotifications,
    ReloadNotifications,
    SaveNotifications,
    ToggleAdvanced,
    OpenCategories,
    PageRoot,
    Draft(NotificationDraft),
    SelectTheme(String),
    Unavailable,
}

type SettingsEventFn = Rc<dyn Fn(&SettingsEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct SettingsContent {
    settings: Settings,
    palette: Palette,
    top_inset: gpui_kit::Pixels,
    server: String,
    email: Entity<InputState>,
    scroll: ScrollHandle,

    desktop_focus: Option<FocusHandle>,
    title_input: Option<Entity<InputState>>,
    on_event: Option<SettingsEventFn>,
}

impl SettingsContent {
    pub(crate) fn new(
        settings: Settings,
        palette: Palette,
        top_inset: gpui_kit::Pixels,
        server: String,
        email: Entity<InputState>,
        scroll: ScrollHandle,
    ) -> Self {
        Self {
            settings,
            palette,
            top_inset,
            server,
            email,
            scroll,

            desktop_focus: None,
            title_input: None,
            on_event: None,
        }
    }

    pub(crate) fn desktop(mut self, focus: FocusHandle) -> Self {
        self.desktop_focus = Some(focus);
        self
    }

    pub(crate) fn profile_title_input(mut self, input: Entity<InputState>) -> Self {
        self.title_input = Some(input);
        self
    }

    pub(crate) fn on_event(
        mut self,
        listener: impl Fn(&SettingsEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(listener));
        self
    }
}
impl RenderOnce for SettingsContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some(focus) = &self.desktop_focus {
            return self.desktop_modal(focus, window, cx).into_any_element();
        }
        let p = self.palette;
        let section = self.settings.section;
        let mut page = div()
            .id("mobile-app-settings")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(p.background);
        if section != SettingsSection::Notifications {
            page = page.child(header(p, section, self.top_inset, &self.on_event));
        }
        page = page.child(match section {
            SettingsSection::Main => self.main(cx).into_any_element(),
            SettingsSection::Profile => {
                let title_focus = ProfileTitleFocus::for_window(window, cx);
                scroll_page(
                    self.scroll.clone(),
                    div().p_3().child(self.desktop_profile(
                        cx.theme(),
                        window.viewport_size().width,
                        &title_focus,
                    )),
                )
                .into_any_element()
            }
            SettingsSection::Schedule => {
                scroll_page(self.scroll.clone(), self.schedule().p_4()).into_any_element()
            }
            SettingsSection::WorkingStatus => scroll_page(
                self.scroll.clone(),
                self.working(window.viewport_size().width).p_4(),
            )
            .into_any_element(),
            SettingsSection::Sessions => {
                scroll_page(self.scroll.clone(), session_history()).into_any_element()
            }
            SettingsSection::Account => self.account().into_any_element(),
            SettingsSection::Cli => {
                scroll_page(self.scroll.clone(), cli_guide().p_4()).into_any_element()
            }
            SettingsSection::Language => {
                scroll_page(self.scroll.clone(), self.regional(cx.theme()).p_4()).into_any_element()
            }
            SettingsSection::Notifications => self.notifications(cx).into_any_element(),
            SettingsSection::Password => self.account().into_any_element(),
            SettingsSection::StatusDefaults => self.status_defaults_page(cx).into_any_element(),
        });
        page.children(self.dates_overlay(cx.theme()))
            .into_any_element()
    }
}

impl SettingsContent {
    fn desktop_modal(
        &self,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let section = self.settings.section;
        let title_focus = ProfileTitleFocus::for_window(window, cx);
        let theme = cx.theme().clone();
        let width = window.viewport_size().width;
        let narrow = width <= px(700.);
        let content = match section {
            SettingsSection::Notifications => self.desktop_notifications(&theme).into_any_element(),
            SettingsSection::Language => self.regional(&theme).into_any_element(),
            SettingsSection::Cli => cli_guide().p_4().into_any_element(),
            SettingsSection::Schedule => self.schedule().into_any_element(),
            SettingsSection::WorkingStatus => self.working(width).into_any_element(),
            SettingsSection::Sessions => session_history().into_any_element(),
            SettingsSection::Password => desktop_password().into_any_element(),
            SettingsSection::StatusDefaults => self.status_defaults_page(cx).into_any_element(),
            _ => self
                .desktop_profile(&theme, width, &title_focus)
                .into_any_element(),
        };
        let on_backdrop = self.on_event.clone();
        let on_escape = self.on_event.clone();

        div()
            .absolute()
            .inset_0()
            .when(narrow, |layer| layer.p_3())
            .when(!narrow, |layer| layer.p_8())
            .child(
                div()
                    .id("desktop-profile-backdrop")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(theme.overlay)
                    .on_click(move |_, window, cx| {
                        if let Some(run) = &on_backdrop {
                            run(&SettingsEvent::Back, window, cx);
                        }
                    }),
            )
            .child(
                div()
                    .id("desktop-profile-modal")
                    .test_support()
                    .role(Role::Dialog)
                    .aria_label("Profile")
                    .track_focus(focus)
                    .occlude()
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            if let Some(run) = &on_escape {
                                run(&SettingsEvent::Back, window, cx);
                            }
                        }
                    })
                    .flex()
                    .flex_col()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(theme.background)
                    .text_color(theme.foreground)
                    .text_sm()
                    .rounded_tl(px(20.))
                    .rounded_tr(px(20.))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(if narrow { 72. } else { 88. }))
                            .flex_shrink_0()
                            .when(narrow, |header| header.pl_5())
                            .when(!narrow, |header| header.pl_6())
                            .pr_4()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(desktop_heading(
                                "desktop-profile-title",
                                "Profile",
                                if narrow { 28. } else { 32. },
                                if narrow { 36. } else { 40. },
                                FontWeight::SEMIBOLD,
                            ))
                            .child(
                                self.settings_button("desktop-profile-close", SettingsEvent::Back)
                                    .accessibility_label("Close profile")
                                    .icon(IconName::Close)
                                    .ghost()
                                    .self_start()
                                    .mt_1p5(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .when(narrow, |body| body.flex_col())
                            .child(self.desktop_navigation(&theme, narrow))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(
                                        div()
                                            .id("desktop-profile-content")
                                            .test_support()
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_y_scroll()
                                            .track_scroll(&self.scroll)
                                            .child(
                                                div()
                                                    .when(narrow, |content| content.p_4())
                                                    .when(!narrow, |content| content.p_6())
                                                    .child(content),
                                            ),
                                    )
                                    .children(
                                        (section == SettingsSection::Notifications
                                            && self.settings.accepted.is_some())
                                        .then(|| self.desktop_notification_footer(&theme, narrow)),
                                    ),
                            ),
                    )
                    .focus_trap("desktop-profile-focus-trap", focus),
            )
            .children(self.dates_overlay(&theme))
    }

    fn settings_button(&self, id: &'static str, event: SettingsEvent) -> Button {
        let run = self.on_event.clone();
        Button::new(id)
            .accessibility_id(id)
            .on_click(move |_, window, cx| {
                if let Some(run) = &run {
                    run(&event, window, cx);
                }
            })
    }

    fn desktop_navigation(&self, theme: &Theme, narrow: bool) -> impl IntoElement {
        let mut destinations = vec![
            (
                SettingsSection::Profile,
                SettingsEvent::OpenProfile,
                "desktop-profile-personal-info",
                "Personal info",
                IconName::UserRound,
            ),
            (
                SettingsSection::Schedule,
                SettingsEvent::OpenSchedule,
                "desktop-profile-schedule",
                "Schedule",
                IconName::Calendar,
            ),
            (
                SettingsSection::WorkingStatus,
                SettingsEvent::OpenWorkingStatus,
                "desktop-profile-working",
                "Working status",
                IconName::UserRound,
            ),
            (
                SettingsSection::Notifications,
                SettingsEvent::OpenNotifications,
                "desktop-profile-notifications",
                "Notifications",
                IconName::Bell,
            ),
            (
                SettingsSection::Language,
                SettingsEvent::OpenLanguage,
                "desktop-profile-language",
                "Language & region",
                IconName::Globe,
            ),
            (
                SettingsSection::Cli,
                SettingsEvent::OpenCli,
                "desktop-profile-cli",
                "Desktop CLI",
                IconName::Monitor,
            ),
            (
                SettingsSection::Password,
                SettingsEvent::OpenPassword,
                "desktop-profile-password",
                "Password",
                IconName::Lock,
            ),
            (
                SettingsSection::Sessions,
                SettingsEvent::OpenSessions,
                "desktop-profile-sessions",
                "Session history",
                IconName::ListFilter,
            ),
        ];
        if self
            .settings
            .profile
            .as_ref()
            .is_some_and(|profile| profile.role == "owner")
        {
            destinations.push((
                SettingsSection::StatusDefaults,
                SettingsEvent::OpenStatusDefaults,
                "desktop-profile-status-defaults",
                "Default status labels",
                IconName::ListFilter,
            ));
        }
        div()
            .id("desktop-profile-navigation")
            .test_support()
            .role(Role::Navigation)
            .aria_label("Profile settings")
            .flex()
            .flex_shrink_0()
            .min_h_0()
            .bg(theme.sidebar)
            .border_color(theme.border)
            .when(narrow, |nav| {
                nav.w_full().flex_wrap().gap_1().border_b_1().p_3()
            })
            .when(!narrow, |nav| {
                nav.flex_col()
                    .w(px(280.))
                    .overflow_y_scroll()
                    .border_r_1()
                    .p_6()
            })
            .children(
                destinations
                    .into_iter()
                    .map(|(section, event, id, label, icon)| {
                        let selected = self.settings.section == section;
                        self.settings_button(id, event)
                            .accessibility_label(label)
                            .ghost()
                            .toggled(selected)
                            .px_2()
                            .when(selected, |button| button.bg(theme.list_active))
                            .when(narrow, |button| button.h_10().icon(icon).label(label))
                            .when(!narrow, |button| {
                                button.w_full().child(
                                    div()
                                        .flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
                                        .text_sm()
                                        .text_color(theme.foreground)
                                        .child(
                                            div()
                                                .text_size(px(16.))
                                                .text_color(if selected {
                                                    theme.info
                                                } else {
                                                    theme.muted_foreground
                                                })
                                                .child(icon),
                                        )
                                        .child(label),
                                )
                            })
                    }),
            )
            .when(self.settings.personal.user.is_some(), |nav| {
                nav.when(!narrow, |nav| {
                    nav.child(div().flex_1().min_h_4()).child(
                        div()
                            .border_t_1()
                            .border_color(theme.border)
                            .pt_3()
                            .px_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Account tools"),
                    )
                })
                .when(
                    self.settings
                        .profile
                        .as_ref()
                        .is_some_and(|p| matches!(p.role.as_str(), "owner" | "member" | "viewer")),
                    |nav| {
                        nav.child(
                            self.settings_button("profile-api-keys", SettingsEvent::ApiKeys)
                                .accessibility_label("API keys")
                                .child(
                                    div()
                                        .flex_1()
                                        .text_xs()
                                        .text_color(theme.info)
                                        .child("API keys"),
                                )
                                .ghost(),
                        )
                    },
                )
                .child(
                    self.settings_button(
                        "profile-copy-link",
                        SettingsEvent::Personal(PersonalEvent::CopyLink),
                    )
                    .accessibility_label("Copy profile link")
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(theme.info)
                            .child("Copy profile link"),
                    )
                    .ghost(),
                )
                .when(!self.settings.personal.link.is_empty(), |d| {
                    d.child(div().text_xs().child(self.settings.personal.link.clone()))
                        .when_some(self.settings.personal.manual_link.as_ref(), |d, input| {
                            d.child(
                                Input::new(input)
                                    .aria_label("Profile settings link")
                                    .readonly(true),
                            )
                        })
                })
            })
    }

    fn desktop_profile(
        &self,
        theme: &Theme,
        width: Pixels,
        title_focus: &ProfileTitleFocus,
    ) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap_6();
        if !self.settings.profile_message.is_empty() {
            let loading = self.settings.profile_loading;
            body = body.child(
                div()
                    .id("desktop-profile-status")
                    .test_support()
                    .role(if loading { Role::Status } else { Role::Alert })
                    .text_color(if loading {
                        theme.muted_foreground
                    } else {
                        theme.danger
                    })
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.settings.profile_message.clone())
                    .when(!loading, |status| {
                        status.child(
                            self.settings_button(
                                "desktop-profile-retry",
                                SettingsEvent::RetryProfile,
                            )
                            .label("Retry loading profile"),
                        )
                    }),
            );
        }
        let Some(profile) = &self.settings.profile else {
            return body;
        };

        let wide = self.desktop_focus.is_some() && width > px(1100.);
        let narrow = width <= px(700.);
        let avatar_width = if wide {
            140.
        } else if narrow {
            64.
        } else {
            100.
        };
        let role = match profile.role.as_str() {
            "owner" => "Owner",
            "member" => "Member",
            "viewer" => "Viewer",
            "guest" => "Guest",
            "admin" => "Admin",
            _ => profile.role.as_str(),
        };
        let identity = div()
            .flex()
            .min_w_0()
            .gap_4()
            .when(wide, |d| d.flex_1())
            .when(narrow, |d| d.flex_col())
            .child(
                self.picture(avatar_width)
                    .when(wide, |d| {
                        d.w(px(180.)).flex_shrink_0().items_center().pt_6()
                    })
                    .when(!wide && !narrow, |d| d.min_w(px(120.))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .flex_1()
                    .min_w_0()
                    .child(self.editable_field(Field::Name, IconName::UserRound))
                    .child(self.desktop_profile_title(theme, profile, title_focus))
                    .child(
                        div()
                            .ml(px(6.))
                            .mt_2()
                            .px_2()
                            .py(px(2.))
                            .line_height(px(20.))
                            .rounded_sm()
                            .bg(theme.list_active)
                            .child(role.to_owned()),
                    ),
            );
        let mut contacts = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(10.))
            .when(wide, |d| d.w(px(280.)).flex_shrink_0());
        for pair in [
            [
                (Field::Email, IconName::Mail),
                (Field::Phone, IconName::Smartphone),
            ],
            [
                (Field::Mobile, IconName::Smartphone),
                (Field::Location, IconName::MapPin),
            ],
        ] {
            let two_columns = !wide && !narrow;
            contacts = contacts.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .when(!two_columns, |d| d.flex_col())
                    .children(pair.into_iter().map(|(field, icon)| {
                        self.editable_field(field, icon)
                            .when(two_columns, |d| d.flex_1())
                    })),
            );
        }
        let secondary_card = || {
            desktop_settings_card(theme)
                .gap(px(10.))
                .when(wide, |d| d.flex_1().min_h(px(436.)))
                .when(!wide && !narrow, |d| d.min_h(px(220.)))
        };
        let personal = &self.settings.personal;
        body.when(
            personal.storage_error || !personal.message.is_empty() || personal.user.is_none(),
            |d| d.child(self.personal_notice()),
        )
        .child(
            desktop_settings_card(theme)
                .id("profile-overview")
                .test_support()
                .gap_4()
                .when(wide, |d| d.flex_row().min_h(px(296.)))
                .child(identity)
                .child(contacts),
        )
        .child(
            div()
                .flex()
                .gap_6()
                .min_w_0()
                .when(!wide, |d| d.flex_col())
                .child(
                    secondary_card()
                        .id("profile-dates-card")
                        .test_support()
                        .child(self.editable_field(Field::Birthday, IconName::Cake))
                        .child(self.editable_field(Field::Anniversary, IconName::Calendar)),
                )
                .child(
                    secondary_card()
                        .id("profile-teams-card")
                        .test_support()
                        .child(self.my_teams()),
                ),
        )
    }
    fn my_teams(&self) -> impl IntoElement {
        let mut card = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_4()
            .min_w_0()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(18.))
                    .child("My teams"),
            );
        if !self.settings.teams_message.is_empty() {
            card = card.child(self.settings.teams_message.clone());
            if !self.settings.teams_message.starts_with("Loading") {
                card = card.child(
                    self.settings_button("profile-retry-teams", SettingsEvent::RetryTeams)
                        .label("Retry my teams"),
                );
            }
        } else if self.settings.my_teams.is_empty() {
            card = card.child(
                div()
                    .text_color(self.palette.secondary)
                    .child("You haven’t joined a team yet."),
            );
        } else {
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .min_w_0()
                    .w_full()
                    .children(self.settings.my_teams.iter().map(|(id, name, avatar)| {
                        let id = *id;
                        let run = self.on_event.clone();
                        Button::new(SharedString::from(format!("profile-team-{id}")))
                            .ghost()
                            .rounded_full()
                            .bg(self.palette.selected)
                            .max_w_full()
                            .gap_2()
                            .px_2()
                            .accessibility_label(name.clone())
                            .child(crate::workspace::directory::avatar(avatar.as_deref(), 24.))
                            .child(div().truncate().min_w_0().child(name.clone()))
                            .on_click(move |_, w, cx| {
                                if let Some(run) = &run {
                                    run(&SettingsEvent::Team(id), w, cx);
                                }
                            })
                    })),
            );
        }
        card.child(
            self.settings_button("profile-teams", SettingsEvent::Teams)
                .ghost()
                .text_color(self.palette.link)
                .label("Explore teams"),
        )
    }
    fn desktop_notifications(&self, theme: &Theme) -> impl IntoElement {
        let settings = &self.settings;
        let mut body = div().flex().flex_col().gap_6().max_w(px(1180.)).child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_3()
                .child(desktop_heading(
                    "desktop-notifications-title",
                    "Notifications",
                    30.,
                    36.,
                    FontWeight::SEMIBOLD,
                ))
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child("Manage your notification preferences"),
                ),
        );
        if cfg!(target_arch = "wasm32") && !settings.personal.dismiss_permission {
            let permission = settings.personal.permission.as_str();
            body=body.child(desktop_settings_card(theme).gap_2().child(
                div().flex().items_center().flex_wrap().gap_3()
                    .child(div().flex().flex_col().flex_1().min_w(px(200.)).gap_1()
                        .child(div().flex().items_center().gap_2().font_weight(FontWeight::SEMIBOLD).child(IconName::Monitor).child("Desktop notifications"))
                        .child(div().text_color(theme.muted_foreground).child("Receive notifications directly on this computer")))
                    .child(self.settings_button("permission-dismiss",SettingsEvent::Personal(PersonalEvent::DismissPermission)).ghost().label("Dismiss"))
                    .child(self.settings_button("permission-request",SettingsEvent::Personal(PersonalEvent::Permission)).primary()
                        .label(match permission{
                            "granted"=>"Browser permission granted",
                            "denied"=>"Blocked in browser settings",
                            "unavailable"=>"Browser permission unavailable",
                            "requesting"=>"Requesting permission…",
                            _=>"Enable desktop notifications"
                        }).disabled(permission!="default"))
            ).child(div().text_xs().text_color(theme.muted_foreground).child(if permission=="unavailable"{
                "This browser needs notification support and a secure context (HTTPS or localhost)."
            }else{
                "Allow notifications in your browser and turn on Desktop notifications below. Keep Boardcraft open in a background tab to receive alerts."
            })));
        }
        if !settings.notifications_message.is_empty() || settings.notifications_loading {
            body = body.child(
                div()
                    .id("desktop-notification-settings-status")
                    .test_support()
                    .role(Role::Status)
                    .text_color(theme.muted_foreground)
                    .child(if settings.notifications_loading {
                        "Loading notification preferences…".to_owned()
                    } else {
                        settings.notifications_message.clone()
                    }),
            );
        }
        let Some(accepted) = &settings.accepted else {
            return body.when(!settings.notifications_loading, |body| {
                body.child(
                    self.settings_button(
                        "desktop-notification-settings-retry",
                        SettingsEvent::RetryNotifications,
                    )
                    .label("Retry loading preferences")
                    .self_start(),
                )
            });
        };
        let draft = &settings.draft;
        let disabled = settings.notifications_loading || settings.saving;
        let delivery = desktop_settings_card(theme)
            .gap_4()
            .child(desktop_notification_row(
                theme,
                "Desktop notifications",
                Some(if cfg!(target_arch = "wasm32") {
                    "Show alerts while this tab is in the background."
                } else {
                    "Connected native alerts; closed-app push is not configured."
                }),
                Switch::new("desktop-notification-push-enabled")
                    .checked(draft.push_enabled)
                    .disabled(disabled)
                    .on_change(self.draft_toggle(|draft, checked| draft.push_enabled = checked)),
            ))
            .child(div().h(px(1.)).bg(theme.border))
            .child(desktop_notification_row(
                theme,
                "Email notifications",
                Some("Received directly to your email"),
                Switch::new("desktop-notification-email-enabled")
                    .checked(draft.email_enabled)
                    .disabled(disabled)
                    .on_change(self.draft_toggle(|draft, checked| draft.email_enabled = checked)),
            ));
        let categories = desktop_settings_card(theme)
            .gap_4()
            .child(self.desktop_notification_group(
                theme,
                "Communication",
                &[
                    ("mentions", "Mentions", draft.mentions, |draft, checked| {
                        draft.mentions = checked
                    }),
                    ("replies", "Replies", draft.replies, |draft, checked| {
                        draft.replies = checked
                    }),
                    (
                        "reactions",
                        "Reactions",
                        draft.reactions,
                        |draft, checked| draft.reactions = checked,
                    ),
                ],
            ))
            .child(div().h(px(1.)).bg(theme.border))
            .child(self.desktop_notification_group(
                theme,
                "Collaboration",
                &[(
                    "assignments",
                    "Assignments",
                    draft.assignments,
                    |draft, checked| draft.assignments = checked,
                )],
            ))
            .child(div().h(px(1.)).bg(theme.border))
            .child(self.desktop_notification_group(
                theme,
                "Automations",
                &[(
                    "automations",
                    "Automation notifications",
                    draft.automations,
                    |draft, checked| draft.automations = checked,
                )],
            ));
        let advanced = desktop_settings_card(theme)
            .gap_4()
            .child(
                self.settings_button(
                    "desktop-notification-advanced",
                    SettingsEvent::ToggleAdvanced,
                )
                .label("Advanced")
                .icon(if settings.advanced {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .aria_expanded(settings.advanced)
                .ghost()
                .self_start(),
            )
            .when(settings.advanced, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .max_w(px(520.))
                        .child("Email address (leave blank to use your login address)")
                        .child(
                            Input::new(&self.email)
                                .id("desktop-notification-email")
                                .aria_label("Email address")
                                .disabled(disabled),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(accepted.delivery_status.clone()),
                        ),
                )
                .child(
                    self.settings_button(
                        "desktop-notification-reload",
                        SettingsEvent::ReloadNotifications,
                    )
                    .label(settings.notifications_reload_label())
                    .disabled(disabled)
                    .self_start(),
                )
            });
        body.child(delivery)
            .child(self.matrix())
            .child(categories)
            .child(advanced)
    }

    fn desktop_notification_footer(&self, theme: &Theme, narrow: bool) -> impl IntoElement {
        let settings = &self.settings;
        let disabled =
            settings.notifications_loading || settings.saving || !settings.notifications_dirty();
        div()
            .flex()
            .flex_shrink_0()
            .justify_end()
            .border_t_1()
            .border_color(theme.border)
            .when(narrow, |footer| footer.px_4().py_2())
            .when(!narrow, |footer| footer.px_6().py_3())
            .child(
                self.settings_button(
                    "desktop-notification-save",
                    SettingsEvent::SaveNotifications,
                )
                .label("Save notification preferences")
                .primary()
                .disabled(disabled),
            )
    }

    fn desktop_notification_group(
        &self,
        theme: &Theme,
        label: &'static str,
        preferences: &[DesktopPreference],
    ) -> impl IntoElement {
        let disabled = self.settings.notifications_loading || self.settings.saving;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
            .children(preferences.iter().map(|&(id, label, checked, write)| {
                desktop_notification_row(
                    theme,
                    label,
                    None,
                    Switch::new(SharedString::from(format!(
                        "desktop-notification-preference-{id}"
                    )))
                    .checked(checked)
                    .disabled(disabled)
                    .on_change(self.draft_toggle(write)),
                )
            }))
    }

    fn main(&self, cx: &mut App) -> impl IntoElement {
        let p = self.palette;
        let settings = &self.settings;
        let profile = settings.profile.as_ref();
        let name = profile.map_or("Reference".to_owned(), |profile| profile.name.clone());
        let profile_initials = initials(&name);
        let view_profile = {
            let run = self.on_event.clone();
            Button::new("mobile-app-view-profile")
                .label("View profile")
                .ghost()
                .text_color(p.accent)
                .disabled(profile.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(run) = &run {
                        run(&SettingsEvent::OpenProfile, window, cx);
                    }
                })
        };
        let mut identity = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(12.))
            .child(
                if let Some(avatar) = profile.and_then(|p| p.avatar_data_url.as_deref()) {
                    crate::workspace::directory::avatar(Some(avatar), 64.)
                } else {
                    div()
                        .size(px(64.))
                        .flex_shrink_0()
                        .rounded(px(32.))
                        .bg(p.selected)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(30.))
                        .text_color(p.foreground)
                        .child(profile_initials)
                },
            )
            .child(
                div()
                    .id("mobile-app-settings-name")
                    .test_support()
                    .text_size(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.foreground)
                    .child(name),
            )
            .child(view_profile);
        if !settings.profile_message.is_empty() {
            identity = identity.child(
                div()
                    .id("mobile-app-settings-status")
                    .px(px(24.))
                    .text_size(px(12.))
                    .text_color(p.secondary)
                    .text_center()
                    .child(settings.profile_message.clone()),
            );
        }
        if settings.profile.is_none()
            && !settings.profile_loading
            && !settings.profile_message.is_empty()
        {
            let run = self.on_event.clone();
            identity = identity.child(
                Button::new("mobile-app-settings-retry-profile")
                    .label("Retry profile")
                    .on_click(move |_, window, cx| {
                        if let Some(run) = &run {
                            run(&SettingsEvent::RetryProfile, window, cx);
                        }
                    }),
            );
        }

        let column = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .px(px(16.))
            .pt(px(8.))
            .pb(px(32.))
            .child(identity)
            .child(connection_card(p, &self.server))
            .child(settings_card(self, cx))
            .child(support_card(p, self.on_event.clone()))
            .child(
                self.settings_button("mobile-logout", SettingsEvent::LogOut)
                    .label("Log out"),
            );
        div()
            .id("mobile-app-settings-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(column)
    }

    fn status_defaults_page(&self, cx: &mut App) -> impl IntoElement {
        let p = self.palette;
        let check = self.settings.status_defaults.as_ref();
        let mut rows = div().flex().flex_col().gap(px(10.));
        for (index, input) in self.settings.status_default_inputs.iter().enumerate() {
            let color = check
                .and_then(|defaults| defaults.labels.get(index))
                .map_or("#c4c4c4", |label| label.color.as_str());
            let swatch =
                Hsla::parse_hex(color).unwrap_or_else(|_| Hsla::parse_hex("#c4c4c4").unwrap());
            let run_up = self.on_event.clone();
            let run_down = self.on_event.clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("status-default-row-{index}")))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().size(px(20.)).rounded(px(10.)).bg(swatch))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(input)
                                .id(SharedString::from(format!("status-default-name-{index}")))
                                .aria_label(format!("Default label {} name", index + 1))
                                .disabled(
                                    self.settings.status_defaults_loading
                                        || self.settings.status_defaults_saving,
                                ),
                        ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("status-default-up-{index}")))
                            .label("↑")
                            .accessibility_label(format!("Move default label {} up", index + 1))
                            .disabled(
                                index == 0
                                    || self.settings.status_defaults_loading
                                    || self.settings.status_defaults_saving,
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(run) = &run_up {
                                    run(
                                        &SettingsEvent::MoveStatusDefault { index, delta: -1 },
                                        window,
                                        cx,
                                    );
                                }
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("status-default-down-{index}")))
                            .label("↓")
                            .accessibility_label(format!("Move default label {} down", index + 1))
                            .disabled(
                                index + 1 >= self.settings.status_default_inputs.len()
                                    || self.settings.status_defaults_loading
                                    || self.settings.status_defaults_saving,
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(run) = &run_down {
                                    run(
                                        &SettingsEvent::MoveStatusDefault { index, delta: 1 },
                                        window,
                                        cx,
                                    );
                                }
                            }),
                    ),
            );
        }
        let dirty = self.settings.status_defaults_dirty(cx);
        let save = self.on_event.clone();
        let retry = self.on_event.clone();
        scroll_page(
            self.scroll.clone(),
            div()
                .id("status-defaults-page")
                .test_support()
                .flex()
                .flex_col()
                .gap(px(14.))
                .px(px(24.))
                .pt(px(8.))
                .pb(px(32.))
                .child(
                    div()
                        .text_size(px(22.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.foreground)
                        .child("Default status labels"),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(p.secondary)
                        .child(
                            "Rename and reorder the labels that appear when someone adds a Status column. Existing columns and imported labels keep their own settings.",
                        ),
                )
                .when(!self.settings.status_defaults_message.is_empty(), |page| {
                    let saved = self.settings.status_defaults_message
                        == "Default status labels saved.";
                    page.child(
                        div()
                            .id("status-defaults-status")
                            .role(if self.settings.status_defaults_loading || saved {
                                Role::Status
                            } else {
                                Role::Alert
                            })
                            .text_size(px(13.))
                            .text_color(if saved {
                                p.accent
                            } else if self.settings.status_defaults_loading {
                                p.secondary
                            } else {
                                p.art_red
                            })
                            .child(self.settings.status_defaults_message.clone()),
                    )
                })
                .child(rows)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            Button::new("status-defaults-save")
                                .label(if self.settings.status_defaults_saving {
                                    "Saving…"
                                } else {
                                    "Save defaults"
                                })
                                .disabled(
                                    !dirty
                                        || self.settings.status_defaults_loading
                                        || self.settings.status_defaults_saving,
                                )
                                .on_click(move |_, window, cx| {
                                    if let Some(run) = &save {
                                        run(&SettingsEvent::SaveStatusDefaults, window, cx);
                                    }
                                }),
                        )
                        .child(
                            Button::new("status-defaults-reload")
                                .label(if dirty {
                                    "Discard edits and reload"
                                } else {
                                    "Reload labels"
                                })
                                .disabled(
                                    self.settings.status_defaults_loading
                                        || self.settings.status_defaults_saving,
                                )
                                .on_click(move |_, window, cx| {
                                    if let Some(run) = &retry {
                                        run(&SettingsEvent::RetryStatusDefaults, window, cx);
                                    }
                                }),
                        ),
                ),
        )
    }

    fn account(&self) -> impl IntoElement {
        let p = self.palette;
        scroll_page(
            self.scroll.clone(),
            div()
                .flex()
                .flex_col()
                .gap(px(20.))
                .p(px(24.))
                .child(div().text_size(px(18.)).text_color(p.foreground).child("Account"))
                .child(div().h(px(1.)).bg(p.outline))
                .child(
                    div()
                        .text_size(px(18.))
                        .text_color(p.foreground)
                        .opacity(0.5)
                        .child("Change password"),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(p.secondary)
                        .child(
                            "Ask your administrator to reset your password, or request a reset from the login screen. Your profile email is separate from your login email.",
                        ),
                ),
        )
    }

    fn notifications(&self, _cx: &mut App) -> impl IntoElement {
        let p = self.palette;
        let settings = &self.settings;
        let categories = settings.page == NotificationsPage::Categories;
        let title = if categories {
            "Mobile Notifications"
        } else {
            "Notification Settings"
        };
        let back = {
            let run = self.on_event.clone();
            div()
                .id("mobile-notification-settings-back")
                .test_support()
                .role(Role::Button)
                .aria_label(if categories {
                    "Back to Notification Settings"
                } else {
                    "Back to app settings"
                })
                .flex()
                .items_center()
                .justify_center()
                .w(px(44.))
                .h(px(48.))
                .text_size(px(30.))
                .text_color(p.foreground)
                .child(IconName::ChevronLeft)
                .on_click(move |_, window, cx| {
                    if let Some(run) = &run {
                        run(
                            &if categories {
                                SettingsEvent::PageRoot
                            } else {
                                SettingsEvent::Back
                            },
                            window,
                            cx,
                        );
                    }
                })
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(16.))
            .pt(self.top_inset + px(4.))
            .child(back)
            .child(
                div()
                    .id("mobile-notification-settings-title")
                    .text_size(px(21.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.foreground)
                    .child(title),
            );
        let mut body = div().flex().flex_col().gap(px(16.));
        if !settings.notifications_message.is_empty() {
            body = body.child(
                div()
                    .id("mobile-notification-settings-status")
                    .test_support()
                    .text_size(px(13.))
                    .text_color(p.secondary)
                    .child(settings.notifications_message.clone()),
            );
        }
        match (&settings.accepted, settings.notifications_loading) {
            (None, _) => {
                let run = self.on_event.clone();
                body = body.child(
                    Button::new("mobile-notification-settings-retry-load")
                        .label("Retry loading preferences")
                        .on_click(move |_, window, cx| {
                            if let Some(run) = &run {
                                run(&SettingsEvent::RetryNotifications, window, cx);
                            }
                        }),
                );
            }
            (Some(accepted), _) if categories => {
                body = body.child(self.categories(accepted));
            }
            (Some(accepted), _) => {
                body = body.child(self.notification_root(accepted, _cx));
            }
        }
        let mut scroll = div()
            .id("mobile-notification-settings-scroll")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(16.))
            .pb(px(100.))
            .child(body.flex_shrink_0());
        if self.settings.accepted.is_some() {
            // SAVE sits below the fields, not inside them.
            let run = self.on_event.clone();
            let saving = self.settings.saving;
            scroll = scroll.child(
                div().flex_shrink_0().pt(px(16.)).child(
                    Button::new("mobile-notification-settings-save")
                        .label("SAVE")
                        .primary()
                        .w_full()
                        .disabled(saving)
                        .on_click(move |_, window, cx| {
                            if let Some(run) = &run {
                                run(&SettingsEvent::SaveNotifications, window, cx);
                            }
                        }),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(p.background)
            .child(header)
            .child(scroll)
    }

    fn notification_root(
        &self,
        accepted: &NotificationSettings,
        _cx: &mut App,
    ) -> impl IntoElement {
        let p = self.palette;
        let settings = &self.settings;
        let draft = &settings.draft;
        let disabled = settings.saving || settings.notifications_loading;
        div()
            .flex()
            .flex_col()
            .when(cfg!(target_os = "android"), |content| content.child(
                self.settings_button("allow-android-notifications",SettingsEvent::AllowDeviceNotifications)
                    .label("Allow Android notifications")
                    .disabled(disabled)
            ))
            .child(toggle_row(
                p,
                "mobile-notification-email-enabled",
                "Email notifications",
                "Received directly to your email",
                draft.email_enabled,
                disabled,
                self.draft_toggle(|draft, checked| draft.email_enabled = checked),
            ))
            .child(divider(p))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(5.))
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .text_color(p.foreground)
                                    .child("Mobile notifications"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.secondary)
                                    .child("Received directly on your device"),
                            ),
                    )
                    .child(
                        Switch::new("mobile-notification-push-enabled")
                            .checked(draft.push_enabled)
                            .color(p.accent)
                            .disabled(disabled)
                            .on_click(self.draft_toggle(|draft, checked| draft.push_enabled = checked)),
                    )
                    .child({
                        let run = self.on_event.clone();
                        div()
                            .id("mobile-notification-categories-open")
                            .test_support()
                            .role(Role::Button)
                            .aria_label("Mobile notification categories")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(44.))
                            .h(px(48.))
                            .text_size(px(23.))
                            .text_color(p.secondary)
                            .child(IconName::Settings2)
                            .on_click(move |_, window, cx| {
                                if let Some(run) = &run {
                                    run(&SettingsEvent::OpenCategories, window, cx);
                                }
                            })
                    }),
            )
            .child(divider(p))
            .child(self.matrix().py_3())
            .child({
                let run = self.on_event.clone();
                let advanced = settings.advanced;
                div()
                    .id("mobile-notification-advanced-toggle")
                    .test_support()
                    .role(Role::Button)
                    .mt(px(20.))
                    .text_size(px(14.))
                    .text_color(p.secondary)
                    .child(if advanced {
                        "Advanced ⌄"
                    } else {
                        "Advanced ›"
                    })
                    .on_click(move |_, window, cx| {
                        if let Some(run) = &run {
                            run(&SettingsEvent::ToggleAdvanced, window, cx);
                        }
                    })
            })
            .children(settings.advanced.then(|| {
                let run = self.on_event.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .pt(px(12.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.foreground)
                            .child("Email address"),
                    )
                    .child(Input::new(&self.email).id("mobile-notification-email"))
                    .child(
                        div()
                            .id("mobile-notification-email-status")
                            .text_size(px(13.))
                            .text_color(p.secondary)
                            .child(accepted.delivery_status.clone()),
                    )
                    .child(
                        div()
                            .mt(px(12.))
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.foreground)
                            .child("Mobile delivery"),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.secondary)
                            .child(
                                "Android alerts require an active connection to Reference. Notifications after the app is killed are not supported. Other platforms' OS alerts are unverified.",
                            ),
                    )
                    .child(
                        Button::new("mobile-notification-settings-reload")
                            .label(settings.notifications_reload_label())
                            .disabled(disabled)
                            .on_click(move |_, window, cx| {
                                if let Some(run) = &run {
                                    run(&SettingsEvent::ReloadNotifications, window, cx);
                                }
                            }),
                    )
            }))
    }

    fn categories(&self, _accepted: &NotificationSettings) -> impl IntoElement {
        let p = self.palette;
        let draft = &self.settings.draft;
        let disabled = self.settings.saving || self.settings.notifications_loading;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mt(px(12.))
                    .mb(px(16.))
                    .text_size(px(17.))
                    .text_color(p.foreground)
                    .child("Notify me on mobile when someone:"),
            )
            .child(
                div()
                    .mb(px(8.))
                    .text_size(px(13.))
                    .text_color(p.secondary)
                    .child("These categories also apply to inbox and email notifications."),
            )
            .child(category_row(
                p,
                "mobile-notification-preference-replies",
                "Replies to an update",
                None,
                draft.replies,
                disabled,
                self.draft_toggle(|draft, checked| draft.replies = checked),
            ))
            .child(divider(p))
            .child(category_row(
                p,
                "mobile-notification-preference-reactions",
                "Reacts to an update",
                None,
                draft.reactions,
                disabled,
                self.draft_toggle(|draft, checked| draft.reactions = checked),
            ))
            .child(divider(p))
            .child(category_row(
                p,
                "mobile-notification-preference-mentions",
                "Mentions me",
                None,
                draft.mentions,
                disabled,
                self.draft_toggle(|draft, checked| draft.mentions = checked),
            ))
            .child(divider(p))
            .child(category_row(
                p,
                "mobile-notification-team-mentions",
                "Mentions my team",
                Some("Not available — team mentions are not supported."),
                false,
                true,
                |_, _, _| {},
            ))
            .child(divider(p))
            .child(category_row(
                p,
                "mobile-notification-preference-assignments",
                "Assigns me to an item",
                None,
                draft.assignments,
                disabled,
                self.draft_toggle(|draft, checked| draft.assignments = checked),
            ))
            .child(divider(p))
            .child(category_row(
                p,
                "mobile-notification-subscriber-replies",
                "Replies to an update I'm subscribed to",
                Some("Not available as a separate rule. Replies use the shared category above."),
                false,
                true,
                |_, _, _| {},
            ))
            .child(divider(p))
            .child(category_row(
                p,
                "mobile-notification-preference-automations",
                "Sends an automation notification",
                None,
                draft.automations,
                disabled,
                self.draft_toggle(|draft, checked| draft.automations = checked),
            ))
    }

    /// One switch handler that writes the whole draft back to the owner.
    fn draft_toggle(
        &self,
        write: impl Fn(&mut NotificationDraft, bool) + 'static,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let run = self.on_event.clone();
        let draft = Rc::new(std::cell::RefCell::new(self.settings.draft.clone()));
        move |checked, window, cx| {
            let mut next = draft.borrow_mut();
            write(&mut next, *checked);
            let value = next.clone();
            if let Some(run) = &run {
                run(&SettingsEvent::Draft(value), window, cx);
            }
        }
    }
}

type DesktopPreference = (
    &'static str,
    &'static str,
    bool,
    fn(&mut NotificationDraft, bool),
);

fn desktop_heading(
    id: &'static str,
    title: &'static str,
    size: f32,
    line_height: f32,
    weight: FontWeight,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Heading)
        .text_size(px(size))
        .line_height(px(line_height))
        .font_weight(weight)
        .child(title)
}

fn desktop_settings_card(theme: &Theme) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .p_6()
        .rounded_lg()
        .border_1()
        .border_color(theme.border)
}

fn session_history() -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .p_3()
        .gap_3()
        .child("Session history")
        .child("Your login stays active until you log out or clear site data.")
        .child("Use Log out in the user menu or App Settings to end this session.")
}
fn desktop_password() -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .max_w(px(660.))
        .child(div().mb_2().child(desktop_heading(
            "desktop-password-title",
            "Password",
            24.,
            32.,
            FontWeight::MEDIUM,
        )))
        .child("Ask your administrator to reset your password. You can also request a reset from the login screen.")
        .child("Your profile email is separate from your login email.")
}

fn desktop_notification_row(
    theme: &Theme,
    label: &'static str,
    description: Option<&'static str>,
    control: Switch,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_1()
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .children(description.map(|description| {
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(description)
                })),
        )
        .child(control.accessibility_label(label).flex_shrink_0().small())
}

fn header(
    p: Palette,
    section: SettingsSection,
    top_inset: gpui_kit::Pixels,
    on_event: &Option<SettingsEventFn>,
) -> impl IntoElement {
    let title = match section {
        SettingsSection::Profile => "Profile",
        SettingsSection::Account => "Account settings",
        SettingsSection::Language => "Language & region",
        SettingsSection::Cli => "Desktop CLI",
        SettingsSection::Schedule => "Schedule",
        SettingsSection::WorkingStatus => "Working status",
        SettingsSection::Sessions => "Session history",
        SettingsSection::StatusDefaults => "Default status labels",
        _ => "",
    };
    let run = on_event.clone();
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .h(top_inset + px(48.))
        .px(px(8.))
        .pt(top_inset)
        .child(
            div()
                .id("mobile-app-settings-back")
                .test_support()
                .role(Role::Button)
                .aria_label("Back")
                .flex()
                .items_center()
                .justify_center()
                .w(px(48.))
                .h(px(48.))
                .text_size(px(27.))
                .text_color(p.foreground)
                .child(IconName::ArrowLeft)
                .on_click(move |_, window, cx| {
                    if let Some(run) = &run {
                        run(&SettingsEvent::Back, window, cx);
                    }
                }),
        )
        .child(
            div()
                .id("mobile-app-settings-title")
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.foreground)
                .child(title),
        )
        .child(div().w(px(48.)).h(px(48.)))
}

fn cli_guide() -> gpui_kit::Div {
    div().flex().flex_col().gap_3().text_sm()
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Control Boardcraft from PowerShell"))
        .child("Sign in to the Windows app and leave it running. Open PowerShell in the folder containing boardcraft.exe.")
        .child(r#".\boardcraft.exe boards list"#)
        .child(r#".\boardcraft.exe items search "Replace router""#)
        .child(r#".\boardcraft.exe --help"#)
        .child("Add --json for scripts. Programs running as your Windows user can read and edit boards with your account’s permissions. Sign out or quit to stop access.")
}

fn connection_card(p: Palette, server: &str) -> impl IntoElement {
    div()
        .id("mobile-app-settings-connection")
        .test_support()
        .flex()
        .items_center()
        .gap(px(0.))
        .rounded(px(18.))
        .bg(p.surface)
        .px(px(16.))
        .py(px(12.))
        .child(
            div()
                .w(px(40.))
                .text_size(px(26.))
                .text_color(p.accent)
                .child(IconName::AppWindow),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(24.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.foreground)
                        .child("Reference"),
                )
                .child(
                    div()
                        .id("mobile-app-settings-connection-label")
                        .test_support()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(p.secondary)
                        .child(server.to_owned()),
                ),
        )
        .child(
            div()
                .w(px(24.))
                .text_size(px(22.))
                .text_color(p.foreground)
                .child(IconName::ChevronDown),
        )
}

fn settings_card(content: &SettingsContent, _cx: &mut App) -> impl IntoElement {
    let p = content.palette;
    let settings = &content.settings;
    let role = settings
        .profile
        .as_ref()
        .map(|profile| match profile.role.as_str() {
            "owner" => "Owner",
            "viewer" => "Viewer",
            "guest" => "Guest",
            _ => "Member",
        })
        .unwrap_or("Account");
    let mut card = div()
        .flex()
        .flex_col()
        .rounded(px(18.))
        .bg(p.surface)
        .px(px(16.))
        .py(px(12.))
        .child(
            div()
                .mt(px(8.))
                .mb(px(12.))
                .text_size(px(24.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.foreground)
                .child("Settings"),
        );
    for (id, title, detail, glyph, event) in [
        (
            "mobile-app-account",
            "Account settings",
            Some(role),
            IconName::CircleUser,
            SettingsEvent::OpenAccount,
        ),
        (
            "mobile-api-keys",
            "API keys",
            None,
            IconName::Key,
            SettingsEvent::ApiKeys,
        ),
        (
            "mobile-app-teams",
            "Teams",
            None,
            IconName::Users,
            SettingsEvent::Teams,
        ),
        (
            "mobile-app-schedule",
            "Schedule",
            None,
            IconName::Calendar,
            SettingsEvent::OpenSchedule,
        ),
        (
            "mobile-app-working",
            "Working status",
            None,
            IconName::UserRound,
            SettingsEvent::OpenWorkingStatus,
        ),
        (
            "mobile-app-notifications",
            "Notification Settings",
            None,
            IconName::Bell,
            SettingsEvent::OpenNotifications,
        ),
        (
            "mobile-app-language",
            "Language",
            Some("English"),
            IconName::Languages,
            SettingsEvent::OpenLanguage,
        ),
        (
            "mobile-app-cli",
            "Desktop CLI",
            None,
            IconName::Monitor,
            SettingsEvent::OpenCli,
        ),
    ] {
        if matches!(event, SettingsEvent::ApiKeys | SettingsEvent::Teams)
            && settings.profile.as_ref().is_some_and(|p| p.role == "guest")
        {
            continue;
        }
        card = card.child(row(content, id, title, detail, glyph, event));
    }
    if settings
        .profile
        .as_ref()
        .is_some_and(|profile| profile.role == "owner")
    {
        card = card.child(row(
            content,
            "mobile-app-administration",
            "Administration",
            None,
            IconName::Settings,
            SettingsEvent::Administration,
        ));
        card = card.child(row(
            content,
            "mobile-app-status-defaults",
            "Default status labels",
            Some("Owner"),
            IconName::ListFilter,
            SettingsEvent::OpenStatusDefaults,
        ));
    }
    card = card.child(theme_row(content));
    if !settings.theme_message.is_empty() {
        card = card.child(
            div()
                .px_3()
                .text_sm()
                .text_color(p.secondary)
                .child(settings.theme_message.clone()),
        );
    }
    for (id, title, detail, glyph) in [
        (
            "mobile-app-privacy",
            "Privacy policy",
            "Unavailable",
            IconName::Shield,
        ),
        (
            "mobile-app-terms",
            "Terms Of Service",
            "Unavailable",
            IconName::FileText,
        ),
        (
            "mobile-app-beta",
            "Join Beta program",
            "Unavailable",
            IconName::Sparkles,
        ),
    ] {
        card = card.child(row(
            content,
            id,
            title,
            Some(detail),
            glyph,
            SettingsEvent::Unavailable,
        ));
    }
    card
}

fn theme_row(content: &SettingsContent) -> impl IntoElement {
    let p = content.palette;
    let row_box = settings_row_shell(
        p,
        "mobile-app-theme",
        "Theme",
        Some(if content.settings.theme_saving {
            "Saving…"
        } else {
            content.settings.theme_label()
        }),
        IconName::Palette,
    );
    let run = content.on_event.clone();
    let saving = content.settings.theme_saving;
    let preference = content
        .settings
        .theme
        .as_ref()
        .map(|theme| theme.preference.clone())
        .unwrap_or_else(|| "system".into());
    row_box
        .on_click(move |_, window, cx| {
            if saving {
                return;
            }
            let run = run.clone();
            let p = p;
            let preference = preference.clone();
            window.open_sheet_at(Placement::Bottom, cx, move |sheet, _, _| {
                sheet
                    .title("Choose theme")
                    .size(px(320.))
                    .rounded(px(20.))
                    .overflow_hidden()
                    .overlay_closable(true)
                    .child(theme_sheet(p, &preference, run.clone()))
            });
        })
        .test_support()
}

fn theme_sheet(p: Palette, preference: &str, run: Option<SettingsEventFn>) -> impl IntoElement {
    let mut choices = div().flex().flex_col().gap(px(6.)).pb(px(8.));
    for (value, label) in crate::theme::CHOICES {
        let selected = preference == value;
        let run = run.clone();
        let value = value.to_owned();
        choices = choices.child(
            div()
                .id(SharedString::from(format!("mobile-theme-{value}")))
                .test_support()
                .role(Role::Button)
                .aria_label(if selected {
                    format!("{label}, selected")
                } else {
                    label.to_owned()
                })
                .flex()
                .items_center()
                .min_h(px(48.))
                .px(px(12.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(18.))
                        .text_color(p.foreground)
                        .child(label),
                )
                .child(
                    div()
                        .w(px(40.))
                        .text_size(px(22.))
                        .text_color(p.foreground)
                        .children(selected.then_some(IconName::Check)),
                )
                .on_click(move |_, window, cx| {
                    if let Some(run) = &run {
                        run(&SettingsEvent::SelectTheme(value.clone()), window, cx);
                    }
                    window.close_sheet(cx);
                }),
        );
    }
    let run = run.clone();
    div().flex().flex_col().gap(px(6.)).child(choices).child(
        Button::new("mobile-theme-cancel")
            .label("Cancel")
            .ghost()
            .on_click(move |_, window, cx| {
                let _ = &run;
                window.close_sheet(cx);
            }),
    )
}

fn row(
    content: &SettingsContent,
    id: &'static str,
    title: &'static str,
    detail: Option<&str>,
    glyph: IconName,
    event: SettingsEvent,
) -> impl IntoElement {
    let run = content.on_event.clone();
    settings_row_shell(content.palette, id, title, detail, glyph)
        .on_click(move |_, window, cx| {
            if let Some(run) = &run {
                run(&event, window, cx);
            }
        })
        .test_support()
}

fn settings_row_shell(
    p: Palette,
    id: &'static str,
    title: &'static str,
    detail: Option<&str>,
    glyph: IconName,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(title)
        .flex()
        .flex_col()
        .h(px(68.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .flex_1()
                .child(
                    div()
                        .w(px(32.))
                        .text_size(px(22.))
                        .text_color(p.foreground)
                        .child(glyph),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(18.))
                        .text_color(p.foreground)
                        .child(title),
                )
                .children(detail.map(|detail| {
                    div()
                        .max_w(px(130.))
                        .truncate()
                        .text_size(px(16.))
                        .text_color(p.secondary)
                        .child(detail.to_owned())
                }))
                .child(
                    div()
                        .w(px(16.))
                        .text_size(px(26.))
                        .text_color(p.secondary)
                        .child(IconName::ChevronRight),
                ),
        )
        .child(div().h(px(1.)).bg(p.outline))
}

fn support_card(p: Palette, run: Option<SettingsEventFn>) -> impl IntoElement {
    let targets = [
        (IconName::BookOpen, "Knowledge base"),
        (IconName::MessageCircle, "Send feedback"),
        (IconName::Star, "Rate the app"),
        (IconName::Flag, "Report a problem"),
        (IconName::CircleQuestionMark, "Ask a question"),
        (IconName::Play, "Intro tutorial"),
    ];
    let mut grid = div().flex().flex_wrap().gap(px(8.)).opacity(0.6);
    for (glyph, label) in targets {
        grid = grid.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .w(px(104.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(56.))
                        .rounded(px(28.))
                        .bg(p.background)
                        .text_size(px(26.))
                        .text_color(p.link)
                        .child(glyph),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(p.foreground)
                        .text_center()
                        .child(label),
                ),
        );
    }
    let _ = run;
    div()
        .id("mobile-app-support")
        .flex()
        .flex_col()
        .gap(px(12.))
        .rounded(px(18.))
        .bg(p.surface)
        .px(px(16.))
        .py(px(12.))
        .child(
            div()
                .mt(px(8.))
                .mb(px(12.))
                .text_size(px(24.))
                .font_weight(FontWeight::BOLD)
                .text_color(p.foreground)
                .child("Support & Feedback"),
        )
        .child(grid)
        .child(
            div()
                .text_size(px(14.))
                .text_color(p.secondary)
                .child("For help with Boardcraft, contact your workspace administrator."),
        )
}

fn scroll_page(scroll: ScrollHandle, content: impl IntoElement) -> impl IntoElement {
    div()
        .id("mobile-app-settings-page-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .child(content)
}

fn divider(p: Palette) -> impl IntoElement {
    div().h(px(1.)).bg(p.outline)
}

fn toggle_row(
    p: Palette,
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    checked: bool,
    disabled: bool,
    handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(20.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(px(17.))
                        .text_color(p.foreground)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.secondary)
                        .child(detail),
                ),
        )
        .child(
            Switch::new(id)
                .checked(checked)
                .color(p.accent)
                .disabled(disabled)
                .on_click(handler),
        )
}

fn category_row(
    p: Palette,
    id: &'static str,
    title: &'static str,
    detail: Option<&'static str>,
    checked: bool,
    disabled: bool,
    handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let mut row = div().flex().items_center().gap(px(12.)).py(px(16.)).child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(17.))
                    .text_color(p.foreground)
                    .child(title),
            )
            .children(detail.map(|detail| {
                div()
                    .text_size(px(13.))
                    .text_color(p.secondary)
                    .child(detail)
            })),
    );
    let mut switch = Switch::new(id)
        .checked(checked)
        .color(p.accent)
        .disabled(disabled);
    switch = switch.on_click(handler);
    row = row.child(switch);
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AnyWindowHandle, AppContext, Bounds, Context, Render, Subscription, TestAppContext,
        WindowBounds, WindowOptions, point, size, test::TestWindowExt,
    };
    use std::cell::RefCell;

    struct ProfileModal {
        focus: FocusHandle,
        email: Entity<InputState>,
        title: Entity<InputState>,
        settings: Settings,
        events: Rc<RefCell<Vec<SettingsEvent>>>,
        title_requests: Vec<ProfileTitleRequest>,
        _title_events: Subscription,
    }

    impl ProfileModal {
        fn title_event(
            &mut self,
            event: &ProfileTitleEvent,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            if let Some(request) = self
                .settings
                .profile_title_event(event, &self.title, window, cx)
            {
                self.title_requests.push(request);
            }
            cx.notify();
        }
    }

    impl Render for ProfileModal {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let events = self.events.clone();
            let modal = cx.weak_entity();
            div()
                .relative()
                .size_full()
                .child(
                    Button::new("background-action")
                        .label("Background action")
                        .on_click(|_, _, _| {}),
                )
                .child(
                    SettingsContent::new(
                        self.settings.clone(),
                        Palette::from_theme(cx),
                        Pixels::ZERO,
                        String::new(),
                        self.email.clone(),
                        ScrollHandle::new(),
                    )
                    .desktop(self.focus.clone())
                    .profile_title_input(self.title.clone())
                    .on_event(move |event, window, cx| {
                        if let SettingsEvent::ProfileTitle(event) = event {
                            _ = modal.update(cx, |modal, cx| modal.title_event(event, window, cx));
                        } else {
                            events.borrow_mut().push(event.clone());
                        }
                    }),
                )
        }
    }

    fn profile_modal(
        width: f32,
        title: Option<&str>,
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Entity<ProfileModal>) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let (window, modal) = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(width), px(650.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    let email = cx.new(|cx| InputState::new(window, cx));
                    let title_input = cx.new(|cx| profile_title_input(window, cx));
                    cx.new(|cx| {
                        let title_events = cx.subscribe_in(
                            &title_input,
                            window,
                            |modal: &mut ProfileModal, input, event, window, cx| {
                                if let Some(SettingsEvent::ProfileTitle(event)) =
                                    profile_title_input_event(input, event, cx)
                                {
                                    modal.title_event(&event, window, cx);
                                }
                            },
                        );
                        ProfileModal {
                            focus: cx.focus_handle().tab_stop(false),
                            email,
                            title: title_input,
                            settings: Settings {
                                section: SettingsSection::Profile,
                                profile: Some(PersonalProfile {
                                    name: "Test Reader".into(),
                                    title: title.map(str::to_owned),
                                    role: "owner".into(),
                                    revision: 3,
                                    ..Default::default()
                                }),
                                ..Default::default()
                            },
                            events: Rc::default(),
                            title_requests: Vec::new(),
                            _title_events: title_events,
                        }
                    })
                },
            )
            .unwrap();
            (window, modal)
        })
    }

    #[gpui_kit::test]
    fn desktop_profile_keeps_narrow_navigation_and_dismissal_reachable(cx: &mut TestAppContext) {
        let (window, modal) = profile_modal(319., None, cx);

        cx.update_window(window, |_, window, cx| {
            modal.update(cx, |modal, cx| {
                modal.settings.personal.user = Some(Rc::new(boardcraft_client::PersonalSettings {
                    name: "Test Reader".into(),
                    revision: 3,
                    ..Default::default()
                }));
                cx.notify();
            });
            window.render_frame(cx);
            let nav = window.find("desktop-profile-navigation").bounds();
            let content = window.find("desktop-profile-content").bounds();
            assert!(nav.bottom() <= content.top());
            assert!(content.size.width > px(240.));
            for id in [
                "desktop-profile-personal-info",
                "desktop-profile-schedule",
                "desktop-profile-working",
                "desktop-profile-notifications",
                "desktop-profile-language",
                "desktop-profile-cli",
                "desktop-profile-password",
                "desktop-profile-sessions",
                "desktop-profile-status-defaults",
            ] {
                let button = window.find(id).bounds();
                assert!(button.left() >= nav.left() && button.right() <= nav.right());
                assert!(button.size.width > px(60.));
            }
            let focus = modal.read(cx).focus.clone();
            focus.focus(window, cx);
            window.press("tab", cx);
            assert_eq!(window.find("desktop-profile-close").focused(), Some(true));
            window.press("shift-tab", cx);
            assert_eq!(window.find("profile-teams").focused(), Some(true));
            for id in [
                "desktop-profile-close",
                "desktop-profile-personal-info",
                "desktop-profile-schedule",
                "desktop-profile-working",
                "desktop-profile-notifications",
                "desktop-profile-language",
                "desktop-profile-cli",
                "desktop-profile-password",
                "desktop-profile-sessions",
                "desktop-profile-status-defaults",
            ] {
                window.press("tab", cx);
                assert_eq!(window.find(id).focused(), Some(true), "tab to {id}");
            }
            window.press("shift-tab", cx);
            assert_eq!(
                window.find("desktop-profile-sessions").focused(),
                Some(true)
            );
            window.press("enter", cx);
            window.click("desktop-profile-notifications", cx);
            window.press("escape", cx);
            window.click_at("desktop-profile-backdrop", point(px(4.), px(4.)), cx);
            window.click("desktop-profile-close", cx);

            assert_eq!(
                modal.read(cx).events.borrow().as_slice(),
                &[
                    SettingsEvent::OpenSessions,
                    SettingsEvent::OpenNotifications,
                    SettingsEvent::Back,
                    SettingsEvent::Back,
                    SettingsEvent::Back,
                ],
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_profile_title_selects_existing_text_cancels_and_saves_on_blur(
        cx: &mut TestAppContext,
    ) {
        let (window, modal) = profile_modal(800., Some("Original"), cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("desktop-profile-edit-title", cx);
            assert_eq!(
                window.find("desktop-profile-title-input").focused(),
                Some(true)
            );
            assert_eq!(
                modal.read(cx).title.read(cx).selected_value().as_str(),
                "Original"
            );

            window.input("Cancelled", cx);
            window.press("escape", cx);
            assert!(window.try_find("desktop-profile-title-input").is_none());
            assert_eq!(
                window.find("desktop-profile-edit-title").focused(),
                Some(true)
            );
            assert!(modal.read(cx).events.borrow().is_empty());
            assert!(modal.read(cx).title_requests.is_empty());
            assert!(
                modal
                    .read(cx)
                    .settings
                    .profile_title
                    .stored_draft()
                    .is_none()
            );

            window.press("enter", cx);
            let at_limit = "🪴".repeat(80);
            window.input(&at_limit, cx);
            window.input("x", cx);
            assert_eq!(
                window.find("desktop-profile-title-input").value(),
                Some(at_limit.as_str())
            );
            window.click("desktop-profile-personal-info", cx);
            assert!(
                window.try_find("desktop-profile-title-saving").is_none(),
                "a routine save shows no status copy"
            );
            assert_eq!(
                modal.read(cx).title_requests,
                [ProfileTitleRequest::Save(
                    boardcraft_client::SaveProfileTitle {
                        expected_revision: 3,
                        title: at_limit
                    },
                )]
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_profile_title_retries_its_base_then_rebases_only_after_review(
        cx: &mut TestAppContext,
    ) {
        use boardcraft_client::SaveProfileTitle;

        let (window, modal) = profile_modal(1000., None, cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("desktop-profile-edit-title", cx);
            assert_eq!(window.find("desktop-profile-title-input").value(), Some(""));
            window.input("  My draft  ", cx);
        })
        .unwrap();
        let mut peer = cx.update(|cx| modal.read(cx).settings.profile.clone().unwrap());
        peer.title = Some("Changed elsewhere".into());
        peer.revision = 4;
        cx.update_window(window, |_, window, cx| {
            modal.update(cx, |modal, cx| {
                modal.settings.accept_profile(peer.clone());
                cx.notify();
            });
            window.render_frame(cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            let save = |revision| {
                ProfileTitleRequest::Save(SaveProfileTitle {
                    expected_revision: revision,
                    title: "My draft".into(),
                })
            };
            assert_eq!(modal.read(cx).title_requests, [save(3)]);
            let conflict = "Your personal settings changed elsewhere. Reload before saving.";
            for requests in [vec![save(3)], vec![save(3), save(3)]] {
                assert_eq!(modal.read(cx).title_requests, requests);
                modal.update(cx, |modal, cx| {
                    modal
                        .settings
                        .finish_profile_title_save(Err(conflict.into()));
                    cx.notify();
                });
                window.render_frame(cx);
                assert_eq!(
                    window.find("desktop-profile-title-recovery").label(),
                    Some(format!("{conflict} Your value is kept.").as_str())
                );
                if requests.len() == 1 {
                    window.click("desktop-profile-title-retry", cx);
                }
            }

            window.click("desktop-profile-title-review", cx);
            assert_eq!(
                window.find("desktop-profile-title-review").label(),
                Some("Loading saved value…")
            );
            assert_eq!(
                modal.read(cx).title_requests,
                [save(3), save(3), ProfileTitleRequest::Review]
            );
            modal.update(cx, |modal, cx| {
                modal.settings.finish_profile_title_review(Ok(peer.clone()));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(
                window.find("desktop-profile-title-conflict").label(),
                Some("Title conflict review")
            );

            window.click("desktop-profile-title-keep", cx);
            assert_eq!(
                modal.read(cx).title_requests,
                [save(3), save(3), ProfileTitleRequest::Review, save(4)]
            );
            modal.update(cx, |modal, cx| {
                peer.revision = 5;
                peer.title = Some("My draft".into());
                modal.settings.finish_profile_title_save(Ok(peer));
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.try_find("desktop-profile-title-recovery").is_none());
            assert!(
                modal
                    .read(cx)
                    .settings
                    .profile_title
                    .stored_draft()
                    .is_none()
            );
            assert_eq!(
                modal
                    .read(cx)
                    .settings
                    .profile
                    .as_ref()
                    .unwrap()
                    .title
                    .as_deref(),
                Some("My draft")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn desktop_profile_title_restores_a_durable_draft_and_can_discard_it(cx: &mut TestAppContext) {
        let (window, modal) = profile_modal(800., Some("Current title"), cx);
        cx.update_window(window, |_, window, cx| {
            modal.update(cx, |modal, cx| {
                assert!(modal.settings.profile_title.restore_draft(
                    r#"{"original":"First title","value":"Retained title","revision":2}"#,
                ));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(
                window.find("desktop-profile-title-recovery").label(),
                Some("Recovered unsaved value.")
            );
            window.click("desktop-profile-edit-title", cx);
            assert_eq!(
                window.find("desktop-profile-title-input").value(),
                Some("Retained title")
            );
            window.input("Cancel this", cx);
            window.press("escape", cx);
            window.click("desktop-profile-title-review", cx);
            modal.update(cx, |modal, cx| {
                let latest = modal.settings.profile.clone().unwrap();
                modal.settings.finish_profile_title_review(Ok(latest));
                cx.notify();
            });
            window.render_frame(cx);
            window.click("desktop-profile-title-discard", cx);
            assert_eq!(modal.read(cx).title_requests, [ProfileTitleRequest::Review]);
            assert!(
                modal
                    .read(cx)
                    .settings
                    .profile_title
                    .stored_draft()
                    .is_none()
            );
            assert!(window.try_find("desktop-profile-title-conflict").is_none());
            window.click("desktop-profile-edit-title", cx);
            assert_eq!(
                window.find("desktop-profile-title-input").value(),
                Some("Current title")
            );
        })
        .unwrap();
    }

    fn accepted() -> NotificationSettings {
        NotificationSettings {
            revision: 2,
            email: Some("owner@example.test".into()),
            ..NotificationSettings::default()
        }
    }

    #[test]
    fn draft_starts_clean_and_becomes_dirty_only_on_a_real_change() {
        let accepted = accepted();
        let mut draft = NotificationDraft::from_accepted(&accepted);
        assert!(!draft.dirty(&accepted));
        draft.email = "  owner@example.test  ".into();
        assert!(!draft.dirty(&accepted), "email comparison is trimmed");
        draft.push_enabled = !accepted.push_enabled;
        assert!(draft.dirty(&accepted));
    }

    #[test]
    fn save_names_the_accepted_revision_and_trims_the_email() {
        let accepted = accepted();
        let mut draft = NotificationDraft::from_accepted(&accepted);
        draft.email = "  new@example.test ".into();
        draft.reactions = false;
        let save = draft.save(&accepted);
        assert_eq!(save.expected_revision, 2);
        assert_eq!(save.email.as_deref(), Some("new@example.test"));
        assert!(!save.reactions);
    }

    #[test]
    fn an_empty_email_saves_as_not_set() {
        let accepted = accepted();
        let mut draft = NotificationDraft::from_accepted(&accepted);
        draft.email = "   ".into();
        assert_eq!(draft.save(&accepted).email, None);
    }

    #[test]
    fn accepting_a_save_replaces_the_baseline_and_clears_the_draft() {
        let mut settings = Settings::default();
        settings.accept_notifications(accepted());
        assert!(!settings.notifications_dirty());
        let mut accepted = accepted();
        accepted.revision = 3;
        accepted.mentions = false;
        settings.accept_notifications(accepted);
        assert_eq!(settings.accepted.as_ref().unwrap().revision, 3);
        assert!(!settings.draft.mentions);
    }

    #[test]
    fn theme_labels_match_saved_appearance_choices() {
        let mut settings = Settings::default();
        assert_eq!(settings.theme_label(), "Match system");
        for (preference, label) in [
            ("light", "Paper"),
            ("dark", "Ink"),
            ("night", "Dusk"),
            ("system", "Match system"),
        ] {
            settings.theme = Some(ThemeState {
                preference: preference.into(),
                palette: Default::default(),
            });
            assert_eq!(settings.theme_label(), label);
        }
    }
}
