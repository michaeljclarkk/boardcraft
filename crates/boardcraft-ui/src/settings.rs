//! The reference mobile app's App Settings: the profile card, the connection card, the
//! Settings rows and the real subpages behind them.
//!
//! Presented only by the mobile shell. Windows and browser keep the reference app's
//! desktop layout and never mount this screen.
//!
//! Only destinations that work are rows: Profile, Account settings, Notification
//! Settings, Language and Theme. Privacy, Terms and Join Beta keep the
//! reference's unavailable labels and open its "Not configured" notice; nothing
//! invents a URL. My Pal, Trash and Archive are not rows because their
//! servers do not exist in this port.
use crate::groups::date_caption;
use crate::home::{Palette, initials};
use boardcraft_mobile_edit_client::{
    NotificationSettings, PersonalProfile, SaveNotificationSettings, ThemeState, UserPresentation,
};
use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TestSupportExt, Window,
    assets::IconName,
    base::Disableable,
    component::{
        Placement, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        switch::Switch,
    },
    div, px,
};
use std::rc::Rc;

/// The visible page inside App Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    #[default]
    Main,
    Profile,
    Account,
    Language,
    Notifications,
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
/// returning, like the reference's process-local draft.
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub section: SettingsSection,
    pub profile: Option<PersonalProfile>,
    pub profile_loading: bool,
    pub profile_message: String,
    pub accepted: Option<NotificationSettings>,
    pub draft: NotificationDraft,
    pub notifications_loading: bool,
    pub saving: bool,
    pub notifications_message: String,
    pub advanced: bool,
    pub page: NotificationsPage,
    pub theme: Option<ThemeState>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            section: SettingsSection::Main,
            profile: None,
            profile_loading: false,
            profile_message: String::new(),
            accepted: None,
            draft: NotificationDraft::default(),
            notifications_loading: false,
            saving: false,
            notifications_message: String::new(),
            advanced: false,
            page: NotificationsPage::Root,
            theme: None,
        }
    }
}

impl Settings {
    /// `ThemeLabel`: the sheet and the row agree on the same four names.
    pub(crate) fn theme_label(&self) -> &'static str {
        match self.theme.as_ref().map(|theme| theme.preference.as_str()) {
            Some("light") => "Light",
            Some("dark") => "Dark",
            Some("night") => "Night",
            _ => "System Default",
        }
    }

    pub(crate) fn notifications_dirty(&self) -> bool {
        self.accepted
            .as_ref()
            .is_some_and(|accepted| self.draft.dirty(accepted))
    }

    pub(crate) fn accept_notifications(&mut self, accepted: NotificationSettings) {
        self.draft = NotificationDraft::from_accepted(&accepted);
        self.accepted = Some(accepted);
    }
}

/// What the screen asks its owner to do. Draft changes carry the whole draft, so
/// the owner never re-derives it from controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SettingsEvent {
    Back,
    OpenProfile,
    OpenAccount,
    OpenLanguage,
    OpenNotifications,
    RetryProfile,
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
    presentation: UserPresentation,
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
        presentation: UserPresentation,
    ) -> Self {
        Self {
            settings,
            palette,
            top_inset,
            server,
            email,
            scroll,
            presentation,
            on_event: None,
        }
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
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
            SettingsSection::Profile => self.profile().into_any_element(),
            SettingsSection::Account => self.account().into_any_element(),
            SettingsSection::Language => self.language().into_any_element(),
            SettingsSection::Notifications => self.notifications(cx).into_any_element(),
        });
        page
    }
}

impl SettingsContent {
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
                    .child(profile_initials),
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
            .child(support_card(p, self.on_event.clone()));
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

    fn profile(&self) -> impl IntoElement {
        let p = self.palette;
        let mut fields = div().flex().flex_col().gap(px(12.));
        match &self.settings.profile {
            Some(profile) => {
                let format = self.presentation.date_format;
                for (label, value) in [
                    ("Name", Some(profile.name.as_str())),
                    ("Title", profile.title.as_deref()),
                    ("Email", profile.email.as_deref()),
                    ("Phone", profile.phone.as_deref()),
                    ("Mobile phone", profile.mobile_phone.as_deref()),
                    ("Location", profile.location.as_deref()),
                ] {
                    fields = fields.child(profile_field(p, label, value));
                }
                fields = fields.child(profile_field(
                    p,
                    "Birthday",
                    profile
                        .birthday
                        .as_deref()
                        .map(|value| date_caption(value, true, format))
                        .as_deref(),
                ));
                fields = fields.child(profile_field(
                    p,
                    "Work anniversary",
                    profile
                        .work_anniversary
                        .as_deref()
                        .map(|value| date_caption(value, true, format))
                        .as_deref(),
                ));
            }
            None => {
                fields = fields.child(
                    div()
                        .text_size(px(15.))
                        .text_color(p.secondary)
                        .child(self.settings.profile_message.clone()),
                );
            }
        }
        scroll_page(
            self.scroll.clone(),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(24.))
                .pt(px(8.))
                .pb(px(32.))
                .child(fields)
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.secondary)
                        .child(
                            "Account profile fields are shared with the web app. This native page displays them without changing mobile settings.",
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

    fn language(&self) -> impl IntoElement {
        let p = self.palette;
        scroll_page(
            self.scroll.clone(),
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .p(px(24.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(20.))
                                .text_color(p.foreground)
                                .child("English"),
                        )
                        .child(disabled_radio(p)),
                )
                .child(div().h(px(1.)).bg(p.outline))
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(p.secondary)
                        .child(
                            "English is the only installed reference app translation. Other source languages are not presented as working choices.",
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
            let categories = categories;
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
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(16.))
            .pb(px(100.))
            .child(body);
        if self.settings.accepted.is_some() {
            // SAVE sits below the fields in the reference, not inside them.
            let run = self.on_event.clone();
            let saving = self.settings.saving;
            scroll = scroll.child(
                div().pt(px(16.)).child(
                    Button::new("mobile-notification-settings-save")
                        .label("SAVE")
                        .bg(p.accent)
                        .text_color(gpui_kit::rgb(0xFFFFFF))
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
                let reload_label = if settings.notifications_dirty() {
                    "Discard edits and reload…"
                } else {
                    "Reload preferences"
                };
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
                            .label(reload_label)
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

fn header(
    p: Palette,
    section: SettingsSection,
    top_inset: gpui_kit::Pixels,
    on_event: &Option<SettingsEventFn>,
) -> impl IntoElement {
    let title = match section {
        SettingsSection::Profile => "Profile",
        SettingsSection::Account => "Account settings",
        SettingsSection::Language => "Choose Language",
        _ => "",
    };
    let run = on_event.clone();
    div()
        .flex()
        .items_center()
        .h(px(48.))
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
    ] {
        card = card.child(row(content, id, title, detail, glyph, event));
    }
    card = card.child(theme_row(content));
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
            "Private build",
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
        Some(content.settings.theme_label()),
        IconName::Palette,
    );
    let run = content.on_event.clone();
    let preference = content
        .settings
        .theme
        .as_ref()
        .map(|theme| theme.preference.clone())
        .unwrap_or_else(|| "system".into());
    row_box
        .on_click(move |_, window, cx| {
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
    for (value, label) in [
        ("light", "Light"),
        ("dark", "Dark"),
        ("system", "System Default"),
    ] {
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
                .child(
                    "The reference app is a private development build. Public support, rating, tutorial and policy destinations are not configured.",
                ),
        )
}

fn profile_field(p: Palette, label: &'static str, value: Option<&str>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .py(px(12.))
        .child(
            div()
                .text_size(px(14.))
                .text_color(p.secondary)
                .child(label),
        )
        .child(
            div().text_size(px(18.)).text_color(p.foreground).child(
                value
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or("Not set")
                    .to_owned(),
            ),
        )
        .child(div().h(px(1.)).bg(p.outline).mt(px(6.)))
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

fn disabled_radio(p: Palette) -> impl IntoElement {
    div()
        .id("mobile-app-english")
        .test_support()
        .size(px(22.))
        .rounded(px(11.))
        .border_1()
        .border_color(p.outline)
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.5)
        .child(div().size(px(12.)).rounded(px(6.)).bg(p.accent))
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
    fn theme_labels_match_the_reference_choices() {
        let mut settings = Settings::default();
        assert_eq!(settings.theme_label(), "System Default");
        for (preference, label) in [
            ("light", "Light"),
            ("dark", "Dark"),
            ("night", "Night"),
            ("system", "System Default"),
        ] {
            settings.theme = Some(ThemeState {
                preference: preference.into(),
                palette: Default::default(),
            });
            assert_eq!(settings.theme_label(), label);
        }
    }
}
