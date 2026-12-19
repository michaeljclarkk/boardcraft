//! Shared profile, regional preferences, schedule and notification controls.
use super::*;
use boardcraft_client::{PersonalEdit, PersonalSettings, UserNotificationChannels};
use gpui_kit::component::{
    checkbox::Checkbox,
    date_picker::{DatePicker, DatePickerState},
    input::Escape,
    menu::{DropdownMenu, PopupMenuItem},
    radio::Radio,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Field {
    Name,
    Email,
    Phone,
    Mobile,
    Location,
    Birthday,
    Anniversary,
    Picture,
    Zone,
    Date,
    Time,
    Week,
}

impl Field {
    pub fn limit(self) -> usize {
        match self {
            Self::Name => 160,
            Self::Email => 254,
            Self::Phone | Self::Mobile => 80,
            Self::Location => 500,
            Self::Birthday | Self::Anniversary => 10,
            _ => usize::MAX,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Email => "Email",
            Self::Phone => "Phone",
            Self::Mobile => "Mobile phone",
            Self::Location => "Location",
            Self::Birthday => "Birthday",
            Self::Anniversary => "Work anniversary",
            Self::Picture => "Profile picture",
            Self::Zone => "Timezone",
            Self::Date => "Date format",
            Self::Time => "Time format",
            Self::Week => "First day displayed on your calendars",
        }
    }
    pub fn value(self, user: &PersonalSettings) -> String {
        let p = &user.profile;
        match self {
            Self::Name => Some(&user.name),
            Self::Email => user.email.as_ref(),
            Self::Phone => p.phone.as_ref(),
            Self::Mobile => p.mobile_phone.as_ref(),
            Self::Location => p.location.as_ref(),
            Self::Birthday => p.birthday.as_ref(),
            Self::Anniversary => p.work_anniversary.as_ref(),
            Self::Picture => p.avatar_data_url.as_ref(),
            Self::Zone => Some(&user.regional_preferences.time_zone),
            Self::Date => Some(&user.regional_preferences.date_format),
            Self::Time => Some(&user.regional_preferences.time_format),
            Self::Week => Some(&user.regional_preferences.week_start),
        }
        .cloned()
        .unwrap_or_default()
    }
    fn display(self, user: &PersonalSettings, value: &str) -> String {
        if self == Self::Zone {
            let i = user.time_zones.iter().position(|z| z == value);
            return zone_label(
                value,
                i.and_then(|i| user.time_zone_offsets.get(i)).copied(),
            );
        }
        match (self, value) {
            (Self::Date, "MONTH_FIRST") => "November 14, 2026",
            (Self::Date, "DAY_FIRST") => "14 November, 2026",
            (Self::Time, "TWELVE_HOUR") => "12 Hours",
            (Self::Time, "TWENTY_FOUR_HOUR") => "24 Hours",
            (Self::Week, "SUNDAY") => "Sunday",
            (Self::Week, "MONDAY") => "Monday",
            _ => value,
        }
        .to_owned()
    }
    pub fn patch(
        self,
        user: &PersonalSettings,
        value: &str,
        expected_revision: i32,
    ) -> PersonalEdit {
        let mut profile = user.profile.clone();
        let mut name = user.name.clone();
        let mut email = user.email.clone();
        let text = value.trim().to_owned();
        let optional = (!text.is_empty()).then(|| text.clone());
        match self {
            Self::Name => name = text,
            Self::Email => email = optional,
            Self::Phone => profile.phone = optional,
            Self::Mobile => profile.mobile_phone = optional,
            Self::Location => profile.location = optional,
            Self::Birthday => profile.birthday = optional,
            Self::Anniversary => profile.work_anniversary = optional,
            Self::Picture => profile.avatar_data_url = optional,
            regional => {
                let mut r = user.regional_preferences.clone();
                match regional {
                    Self::Zone => r.time_zone = text,
                    Self::Date => r.date_format = text,
                    Self::Time => r.time_format = text,
                    Self::Week => r.week_start = text,
                    _ => unreachable!(),
                }
                return PersonalEdit::Regional {
                    expected_revision,
                    regional_preferences: r,
                };
            }
        }
        PersonalEdit::Profile {
            expected_revision,
            name,
            email,
            profile,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct FieldDraft {
    pub original: String,
    pub value: String,
    pub revision: i32,
}
impl FieldDraft {
    pub fn new(field: Field, user: &PersonalSettings) -> Self {
        let value = field.value(user);
        Self {
            original: value.clone(),
            value,
            revision: user.revision,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Retained {
    #[serde(default)]
    pub fields: BTreeMap<Field, FieldDraft>,
    pub pending: Option<PersonalEdit>,
    #[serde(default)]
    pub time_off_submitted: bool,
    pub status: Option<PersonalEdit>,
    pub channels: Option<PersonalEdit>,
}
impl Retained {
    pub fn retain(&mut self, field: Field, draft: FieldDraft) {
        if draft.value == draft.original {
            self.fields.remove(&field);
        } else {
            self.fields.insert(field, draft);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Personal {
    pub user: Option<Rc<PersonalSettings>>,
    pub year: i32,
    pub channels: UserNotificationChannels,
    pub retained: Retained,
    pub editing: Option<Field>,
    pub input: Option<Entity<InputState>>,
    pub opening: Option<FieldDraft>,
    pub reviewing: Option<Field>,
    pub reviewed_field: Option<(Field, i32)>,
    pub field_errors: BTreeMap<Field, String>,
    pub field_triggers: BTreeMap<Field, FocusHandle>,
    pub field_picker: Option<Entity<DatePickerState>>,
    pub start: Option<Entity<InputState>>,
    pub end: Option<Entity<InputState>>,
    pub start_picker: Option<Entity<DatePickerState>>,
    pub end_picker: Option<Entity<DatePickerState>>,
    pub dialog_focus: Option<FocusHandle>,
    pub previous_focus: Option<FocusHandle>,
    pub zone_search: Option<Entity<InputState>>,
    pub zone_term: String,
    pub active_zone: usize,
    pub zone_scroll: gpui_kit::ScrollHandle,
    pub rebase_time_off: bool,
    pub message: String,
    pub link: String,
    pub manual_link: Option<Entity<InputState>>,
    pub muted: bool,
    pub permission: String,
    pub dismiss_permission: bool,
    pub date_dialog: bool,
    pub status_submitted: bool,
    pub time_off_conflict: bool,
    pub storage_error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PersonalEvent {
    Permission,
    DismissPermission,
    Edit(Field),
    Save(Field),
    Cancel,
    DiscardField(Field),
    ReviewField(Field),
    Review,
    Keep(Field),
    Picture(bool),
    Regional(Field, String),
    Zones,
    ZoneIndex(usize),
    Year(i32),
    TimeOff,
    Remove(Uuid),
    Status(String),
    Quiet(bool),
    Dates,
    CloseDates,
    ClearDates,
    SubmitDates,
    Retry,
    Discard,
    Rebase,
    Channels(UserNotificationChannels),
    Muted,
    CopyLink,
}
pub(crate) const STATUSES: [(&str, &str); 8] = [
    ("IN_OFFICE", "In the office"),
    ("WORKING_FROM_HOME", "Working from home"),
    ("OUT_SICK", "Out sick"),
    ("ON_BREAK", "On break"),
    ("OUT_OF_OFFICE", "Out of office"),
    ("WORKING_OUTSIDE", "Working outside"),
    ("FAMILY_TIME", "Family time"),
    ("DO_NOT_DISTURB", "Do not disturb"),
];
pub(crate) fn status_name(kind: &str) -> &'static str {
    STATUSES
        .iter()
        .find(|(key, _)| *key == kind)
        .map_or("In the office", |(_, label)| *label)
}
impl SettingsSection {
    pub(crate) fn path(self) -> Option<&'static str> {
        Some(match self {
            Self::Profile => "profile",
            Self::Language => "language-region",
            Self::Pal => "sidekick",
            Self::Schedule => "schedule",
            Self::WorkingStatus => "working-status",
            Self::Notifications => "notifications",
            Self::Password => "password",
            Self::Sessions => "sessions",
            _ => return None,
        })
    }
}
fn column() -> gpui_kit::Div {
    div().flex().flex_col().min_w_0().gap_3()
}
fn line() -> gpui_kit::Div {
    div().flex().flex_wrap().items_center().gap_2()
}
fn heading(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_xl()
        .child(text.into())
}
fn zone_label(zone: &str, offset: Option<i32>) -> String {
    let Some(minutes) = offset else {
        return zone.to_owned();
    };
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.unsigned_abs();
    let city = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
    format!("(GMT{sign}{:02}:{:02}) {city}", minutes / 60, minutes % 60)
}

fn date(text: &str, month_first: bool) -> String {
    let parts = text.split('-').collect::<Vec<_>>();
    if let [y, m, d] = parts.as_slice() {
        if month_first {
            format!("{m}/{d}/{y}")
        } else {
            format!("{d}/{m}/{y}")
        }
    } else {
        text.to_owned()
    }
}
impl SettingsContent {
    fn personal_button(
        &self,
        id: &'static str,
        text: impl Into<SharedString>,
        event: PersonalEvent,
    ) -> Button {
        self.settings_button(id, SettingsEvent::Personal(event))
            .label(text.into())
            .disabled(self.settings.saving)
    }
    fn personal_radio(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        event: PersonalEvent,
    ) -> impl IntoElement {
        let run = self.on_event.clone();
        Radio::new(id)
            .checked(checked)
            .label(label)
            .disabled(self.settings.saving)
            .on_click(move |_, w, cx| {
                if let Some(run) = &run {
                    run(&SettingsEvent::Personal(event.clone()), w, cx);
                }
            })
    }

    pub(super) fn editable_field(&self, field: Field, icon: IconName) -> gpui_kit::Div {
        let p = &self.settings.personal;
        let label = field.label();
        let value = p
            .retained
            .fields
            .get(&field)
            .map(|d| d.value.clone())
            .or_else(|| p.user.as_ref().map(|u| field.value(u)))
            .unwrap_or_default();
        let name = field == Field::Name;
        let desktop = self.desktop_focus.is_some();
        let placeholder = value.is_empty();
        let mut body = column().w_full().gap_0().when(!name, |d| {
            d.child(
                line()
                    .h(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon)
                    .child(label),
            )
        });
        if p.editing == Some(field)
            && let Some(input) = &p.input
        {
            let run = self.on_event.clone();
            let outside = self.on_event.clone();
            return body
                .child(
                    div()
                        .id("profile-editor")
                        .when(!name, |d| d.pl(px(18.)))
                        .on_mouse_down_out(move |event, w, cx| {
                            if !matches!(field, Field::Birthday | Field::Anniversary)
                                && event.button == gpui_kit::MouseButton::Left
                                && let Some(run) = &outside
                            {
                                run(&SettingsEvent::Personal(PersonalEvent::Save(field)), w, cx);
                            }
                        })
                        .capture_action(move |_: &Escape, w, cx| {
                            cx.stop_propagation();
                            if let Some(run) = &run {
                                run(&SettingsEvent::Personal(PersonalEvent::Cancel), w, cx);
                            }
                        })
                        .child(
                            Input::new(input)
                                .id("profile-value")
                                .accessibility_id("profile-value")
                                .w_full()
                                .when(name && desktop, |input| {
                                    input.h(px(44.)).text_size(px(30.)).line_height(px(40.))
                                })
                                .aria_label(label)
                                .when_some(p.field_picker.as_ref(), |input, picker| {
                                    input.suffix(calendar_icon(picker))
                                })
                                .disabled(self.settings.saving),
                        ),
                )
                .when(p.field_picker.is_some(), |body| {
                    body.child(
                        line()
                            .child(self.personal_button(
                                "profile-apply-date",
                                "Save",
                                PersonalEvent::Save(field),
                            ))
                            .child(self.personal_button(
                                "profile-cancel-date",
                                "Cancel",
                                PersonalEvent::Cancel,
                            )),
                    )
                });
        }
        let run = self.on_event.clone();
        let caption = if value.is_empty() {
            format!(
                "Add {}{}",
                if matches!(field, Field::Name) {
                    "your "
                } else if field == Field::Email {
                    "an "
                } else {
                    "a "
                },
                label.to_lowercase()
            )
        } else if matches!(field, Field::Birthday | Field::Anniversary) {
            date(
                &value,
                p.user
                    .as_ref()
                    .is_some_and(|u| u.regional_preferences.date_format == "MONTH_FIRST"),
            )
        } else {
            value
        };
        let id = SharedString::from(format!("profile-edit-{field:?}"));
        body = body.child(
            div().min_w_0().when(!name, |d| d.pl(px(18.))).child(
                Button::new(id.clone())
                    .accessibility_id(id)
                    .when_some(p.field_triggers.get(&field), |button, trigger| {
                        button.track_focus(trigger)
                    })
                    .accessibility_label(format!("Edit {}", label.to_lowercase()))
                    .ghost()
                    .w_full()
                    .px(px(6.))
                    .py(px(2.))
                    .h(px(if name || !desktop { 44. } else { 28. }))
                    .justify_start()
                    .tooltip(caption.clone())
                    .disabled(self.settings.saving || p.user.is_none())
                    .child(
                        div()
                            .min_w_0()
                            .w_full()
                            .truncate()
                            .when(placeholder, |d| d.text_color(self.palette.secondary))
                            .when(name, |d| {
                                d.text_size(px(if desktop { 30. } else { 24. }))
                                    .line_height(px(40.))
                                    .font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(caption),
                    )
                    .on_click(move |_, w, cx| {
                        if let Some(run) = &run {
                            run(&SettingsEvent::Personal(PersonalEvent::Edit(field)), w, cx)
                        }
                    }),
            ),
        );
        body.child(self.field_recovery(field))
    }

    pub(super) fn picture(&self, size: f32) -> gpui_kit::Div {
        let profile = self.settings.profile.as_ref();
        let image = self
            .settings
            .personal
            .retained
            .fields
            .get(&Field::Picture)
            .map(|d| d.value.as_str())
            .or_else(|| profile.and_then(|p| p.avatar_data_url.as_deref()))
            .filter(|v| !v.is_empty());
        let mut body = column().items_start().max_w(px(190.));
        let avatar = if image.is_some() {
            crate::workspace::directory::avatar(image, size)
        } else {
            div()
                .size(px(size))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(self.palette.selected)
                .text_size(px(size * 0.34))
                .font_weight(FontWeight::MEDIUM)
                .child(initials(profile.map_or("", |p| &p.name)))
        };
        if self.desktop_focus.is_some() && size >= 140. {
            let run = self.on_event.clone();
            let has_image = image.is_some();
            let trigger = Button::new("profile-picture")
                .accessibility_id("profile-picture")
                .accessibility_label("Profile picture")
                .tooltip("Profile picture")
                .ghost()
                .rounded_full()
                .size(px(size))
                .p_0()
                .disabled(self.settings.saving || self.settings.personal.user.is_none())
                .child(
                    avatar.relative().group("profile-avatar").child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(self.palette.background.opacity(0.8))
                            .opacity(0.)
                            .group_hover("profile-avatar", |d| d.opacity(1.))
                            .text_sm()
                            .child("Edit picture"),
                    ),
                )
                .dropdown_menu(move |menu, _, _| {
                    let change = run.clone();
                    let remove = run.clone();
                    let working = run.clone();
                    menu.item(PopupMenuItem::new("Change profile picture").on_click(
                        move |_, w, cx| {
                            if let Some(run) = &change {
                                run(
                                    &SettingsEvent::Personal(PersonalEvent::Picture(true)),
                                    w,
                                    cx,
                                );
                            }
                        },
                    ))
                    .item(
                        PopupMenuItem::new("Remove profile picture")
                            .disabled(!has_image)
                            .on_click(move |_, w, cx| {
                                if let Some(run) = &remove {
                                    run(
                                        &SettingsEvent::Personal(PersonalEvent::Picture(false)),
                                        w,
                                        cx,
                                    );
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Working status").on_click(move |_, w, cx| {
                            if let Some(run) = &working {
                                run(&SettingsEvent::OpenWorkingStatus, w, cx);
                            }
                        }),
                    )
                });
            return body
                .child(trigger)
                .child(self.field_recovery(Field::Picture));
        }
        body = body.child(avatar);
        body = body.child(
            self.personal_button(
                "profile-picture",
                "Change profile picture",
                PersonalEvent::Picture(true),
            )
            .small(),
        );
        if image.is_some() {
            body = body.child(
                self.personal_button(
                    "profile-remove-picture",
                    "Remove profile picture",
                    PersonalEvent::Picture(false),
                )
                .small(),
            );
        }
        body.child(self.field_recovery(Field::Picture)).child(
            self.settings_button("profile-working-status", SettingsEvent::OpenWorkingStatus)
                .label(
                    self.settings
                        .personal
                        .user
                        .as_ref()
                        .map_or("Working status", |u| {
                            status_name(&u.effective_working_status)
                        }),
                )
                .small(),
        )
    }

    fn field_recovery(&self, field: Field) -> gpui_kit::Div {
        let p = &self.settings.personal;
        let Some(draft) = p.retained.fields.get(&field) else {
            return div();
        };
        if self.settings.saving || p.editing == Some(field) {
            return div();
        }
        let action = |name: &str, label: &'static str, event: PersonalEvent| {
            let run = self.on_event.clone();
            let id = SharedString::from(format!("personal-{name}-{field:?}"));
            Button::new(id.clone())
                .accessibility_id(id)
                .label(label)
                .small()
                .on_click(move |_, w, cx| {
                    if let Some(run) = &run {
                        run(&SettingsEvent::Personal(event.clone()), w, cx);
                    }
                })
        };
        let mut body = column().gap_1().text_sm().child(
            p.field_errors
                .get(&field)
                .cloned()
                .unwrap_or_else(|| "Recovered unsaved value.".into()),
        );
        if p.reviewed_field
            .is_some_and(|(reviewed, _)| reviewed == field)
            && let Some(user) = &p.user
        {
            if field == Field::Picture {
                body =
                    body.child("Latest saved picture")
                        .child(crate::workspace::directory::avatar(
                            user.profile.avatar_data_url.as_deref(),
                            72.,
                        ));
            } else {
                body = body
                    .child(format!(
                        "Latest saved: {}",
                        field.display(user, &field.value(user))
                    ))
                    .child(format!(
                        "Your unsaved value: {}",
                        field.display(user, &draft.value)
                    ));
            }
            body.child(
                line()
                    .child(action(
                        "discard",
                        "Discard draft and use saved value",
                        PersonalEvent::DiscardField(field),
                    ))
                    .child(action(
                        "keep",
                        "Keep my value and retry",
                        PersonalEvent::Keep(field),
                    )),
            )
        } else {
            body.child(
                line()
                    .child(action("retry", "Retry", PersonalEvent::Save(field)))
                    .child(action(
                        "review",
                        "Review saved value",
                        PersonalEvent::ReviewField(field),
                    ))
                    .child(action(
                        "cancel",
                        "Discard draft",
                        PersonalEvent::DiscardField(field),
                    )),
            )
        }
    }
    pub(super) fn personal_notice(&self) -> gpui_kit::Div {
        let p = &self.settings.personal;
        let mut body = column();
        if p.storage_error {
            body = body.child(
                "This draft could not be retained. Keep this screen open until the save completes.",
            );
        }
        if !p.message.is_empty() {
            body = body.child(
                div()
                    .id("personal-message")
                    .test_support()
                    .aria_label(p.message.clone())
                    .child(p.message.clone()),
            );
        }
        if p.user.is_none() && !self.settings.profile_loading {
            body = body.child(
                self.settings_button("personal-reload", SettingsEvent::RetryProfile)
                    .label("Retry loading profile"),
            );
        }
        body
    }

    pub(super) fn regional(&self, theme: &Theme) -> gpui_kit::Div {
        let p = &self.settings.personal;
        let mut body = column()
            .max_w(px(690.))
            .child(
                heading("Language & region").when(self.desktop_focus.is_some(), |d| {
                    d.text_size(px(32.)).line_height(px(40.))
                }),
            )
            .child(self.personal_notice());
        let Some(user) = &p.user else { return body };
        let r = &user.regional_preferences;
        body = body
            .child("Language")
            .child(
                Button::new("profile-language")
                    .label("English")
                    .max_w(px(304.))
                    .disabled(true),
            )
            .child(div().text_color(theme.muted_foreground).child(
                "Only English is available. Full interface localization is not implemented.",
            ))
            .child("Timezone")
            .child(
                self.personal_button(
                    "profile-zone",
                    Field::Zone.display(
                        user,
                        p.retained
                            .fields
                            .get(&Field::Zone)
                            .map_or(&r.time_zone, |draft| &draft.value),
                    ),
                    PersonalEvent::Zones,
                )
                .max_w(px(304.)),
            );
        if let Some(search) = &p.zone_search {
            let term = p.zone_term.to_lowercase().replace('_', " ");
            let mut zones: Vec<_> = user
                .time_zones
                .iter()
                .enumerate()
                .map(|(i, z)| (z, zone_label(z, user.time_zone_offsets.get(i).copied())))
                .filter(|(z, label)| {
                    z.to_lowercase().replace('_', " ").contains(&term)
                        || label.to_lowercase().contains(&term)
                })
                .collect();
            zones.sort_by_key(|(z, _)| (*z != &r.time_zone, z.as_str() != "UTC"));
            let len = zones.len();
            let active = p.active_zone.min(len.saturating_sub(1));
            let selected = zones.get(active).map(|(zone, _)| (*zone).clone());
            let run = self.on_event.clone();
            body = body.child(
                div()
                    .id("zone-editor")
                    .on_key_down(move |e: &KeyDownEvent, w, cx| {
                        let command = match e.keystroke.key.as_str() {
                            "escape" => PersonalEvent::Zones,
                            "up" if len > 0 => PersonalEvent::ZoneIndex((active + len - 1) % len),
                            "down" if len > 0 => PersonalEvent::ZoneIndex((active + 1) % len),
                            "enter" if selected.is_some() => {
                                PersonalEvent::Regional(Field::Zone, selected.clone().unwrap())
                            }
                            _ => return,
                        };
                        cx.stop_propagation();
                        if let Some(run) = &run {
                            run(&SettingsEvent::Personal(command), w, cx);
                        }
                    })
                    .child(
                        Input::new(search)
                            .id("profile-zone-input")
                            .aria_label("Search timezones"),
                    ),
            );
            let mut choices = div()
                .id("profile-zones")
                .track_scroll(&p.zone_scroll)
                .overflow_y_scroll()
                .max_h(px(210.));
            for (index, (zone, label)) in zones.into_iter().enumerate() {
                let run = self.on_event.clone();
                let zone = zone.clone();
                choices = choices.child(
                    Button::new(SharedString::from(format!("timezone-{zone}")))
                        .label(label)
                        .w_full()
                        .ghost()
                        .when(index == active, |button| button.bg(theme.list_active))
                        .justify_start()
                        .on_click(move |_, w, cx| {
                            if let Some(run) = &run {
                                run(
                                    &SettingsEvent::Personal(PersonalEvent::Regional(
                                        Field::Zone,
                                        zone.clone(),
                                    )),
                                    w,
                                    cx,
                                )
                            }
                        }),
                );
            }
            if len == 0 {
                choices = choices.child("No matching options.");
            }
            body = body.child(choices);
        }
        body = body.child(self.field_recovery(Field::Zone));
        for (field, current, options) in [
            (
                Field::Time,
                &r.time_format,
                [
                    ("TWELVE_HOUR", "12 Hours   12:40 AM"),
                    ("TWENTY_FOUR_HOUR", "24 Hours   00:40"),
                ],
            ),
            (
                Field::Date,
                &r.date_format,
                [
                    ("MONTH_FIRST", "November 14, 2026"),
                    ("DAY_FIRST", "14 November, 2026"),
                ],
            ),
            (
                Field::Week,
                &r.week_start,
                [("SUNDAY", "Sunday"), ("MONDAY", "Monday")],
            ),
        ] {
            body = body.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .mt_3()
                    .child(field.label()),
            );
            for (value, label) in options {
                body = body.child(self.personal_radio(
                    value,
                    label,
                    p.retained.fields.get(&field).map_or(current, |d| &d.value) == value,
                    PersonalEvent::Regional(field, value.into()),
                ));
            }
            body = body.child(self.field_recovery(field));
        }
        body
    }
}

fn calendar_icon(picker: &Entity<DatePickerState>) -> gpui_kit::Div {
    div().w(px(30.)).h(px(38.)).overflow_hidden().child(
        DatePicker::new(picker)
            .large()
            .appearance(false)
            .cleanable(false)
            .w(px(48.))
            .ml(px(-18.))
            .h(px(38.)),
    )
}
impl SettingsContent {
    pub(super) fn dates_overlay(&self, theme: &Theme) -> Option<impl IntoElement> {
        let p = &self.settings.personal;
        let status = self.settings.section == SettingsSection::WorkingStatus;
        if !(status && p.date_dialog
            || self.settings.section == SettingsSection::Schedule
                && matches!(p.retained.pending, Some(PersonalEdit::AddTimeOff { .. })))
        {
            return None;
        }
        let focus = p.dialog_focus.as_ref()?;
        let title = if status { "Choose dates" } else { "Add PTO" };
        let event = if status {
            PersonalEvent::CloseDates
        } else {
            PersonalEvent::Discard
        };
        let close = self.on_event.clone();
        let mut body = column()
            .id("personal-date-dialog")
            .test_support()
            .role(Role::Dialog)
            .aria_label(title)
            .track_focus(focus)
            .w_full()
            .max_w(px(480.))
            .min_h_0()
            .overflow_y_scroll()
            .p_5()
            .rounded_lg()
            .shadow_lg()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_sm()
            .child(
                line().justify_between().child(heading(title)).child(
                    self.personal_button("dates-close", "×", event.clone())
                        .accessibility_label(format!("Close {title}"))
                        .ghost(),
                ),
            );
        if !status {
            body = body.child("Select the dates for your personal time off.");
        }
        let busy = self.settings.saving;
        let locked = if status {
            p.status_submitted
        } else {
            p.retained.time_off_submitted
        };
        let complete = match if status {
            &p.retained.status
        } else {
            &p.retained.pending
        } {
            Some(PersonalEdit::WorkingStatus {
                working_status: s, ..
            }) => {
                s.start_date.as_deref().is_some_and(|v| !v.is_empty())
                    && s.end_date.as_deref().is_some_and(|v| !v.is_empty())
            }
            Some(PersonalEdit::AddTimeOff {
                start_date,
                end_date,
                ..
            }) => !start_date.is_empty() && !end_date.is_empty(),
            _ => false,
        };
        if !p.message.is_empty() || (locked && !busy) {
            body = body.child(div().text_color(theme.danger).child(p.message.clone()));
            if status {
                body = body.child(self.personal_button(
                    "dates-retry",
                    "Retry save",
                    PersonalEvent::Retry,
                ));
            } else {
                body = body.child(if locked {
                    "The original dates and retry identity are kept. Retry Add, or reload to review the latest schedule."
                } else {
                    "Your dates are kept. Correct the entry and retry Add."
                });
                body = body.child(
                    line()
                        .flex_wrap()
                        .child(self.personal_button(
                            "pto-review",
                            "Reload latest",
                            PersonalEvent::Review,
                        ))
                        .when(p.time_off_conflict, |d| {
                            d.child(self.personal_button(
                                "pto-rebase",
                                "Use latest revision and review dates",
                                PersonalEvent::Rebase,
                            ))
                        }),
                );
            }
        }
        for (label, id, input, picker) in [
            ("Start date", "personal-start", &p.start, &p.start_picker),
            ("End date", "personal-end", &p.end, &p.end_picker),
        ] {
            if let (Some(input), Some(picker)) = (input, picker) {
                body = body.child(label).child(
                    Input::new(input)
                        .id(id)
                        .accessibility_id(id)
                        .aria_label(label)
                        .disabled(busy || locked)
                        .large()
                        .w_full()
                        .when(!busy && !locked, |input| {
                            input.suffix(calendar_icon(picker))
                        }),
                );
            }
        }
        let dismiss = event.clone();
        let buttons = line()
            .flex_wrap()
            .justify_end()
            .child(self.personal_button("dates-cancel", "Cancel", event))
            .when(status, |d| {
                d.child(
                    self.personal_button("dates-clear", "Clear dates", PersonalEvent::ClearDates)
                        .disabled(busy || locked),
                )
            })
            .child(
                self.personal_button(
                    "dates-apply",
                    if status {
                        "Apply dates"
                    } else if busy {
                        "Adding…"
                    } else {
                        "Add"
                    },
                    PersonalEvent::SubmitDates,
                )
                .disabled(busy || !complete || (status && locked))
                .primary(),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.overlay)
                .p_4()
                .child(
                    body.child(buttons)
                        .capture_action(move |_: &Escape, w, cx| {
                            cx.stop_propagation();
                            if !busy && let Some(run) = &close {
                                run(&SettingsEvent::Personal(dismiss.clone()), w, cx);
                            }
                        })
                        .focus_trap("personal-date-dialog", focus),
                ),
        )
    }
    pub(super) fn schedule(&self) -> gpui_kit::Div {
        let p = &self.settings.personal;
        let desktop = self.desktop_focus.is_some();
        let mut body = column().gap_4().child(
            heading("Schedule").when(desktop, |d| d.text_size(px(32.)).line_height(px(40.))),
        );
        if p.user.is_none() || p.storage_error || !p.message.is_empty() {
            body = body.child(self.personal_notice());
        }
        let Some(user) = &p.user else { return body };
        body=body.child(line().justify_between().gap_4()
            .child(div().flex_1().min_w(px(175.)).text_color(self.palette.secondary).when(desktop,|d|d.text_size(px(16.)))
                .child("Choose dates from the calendar or use “Add PTO” to add your personal time off."))
            .child(self.personal_button("personal-add-pto","Add time off",PersonalEvent::TimeOff)
                .icon(IconName::Plus).h(px(40.)).primary().disabled(self.settings.saving||p.retained.pending.is_some())))
            .child(line().justify_between().mt_4().child(line().font_weight(FontWeight::SEMIBOLD).child(IconName::Clock).child("Working days and hours")).child("Weekly capacity: 45h"));
        let mut hours = div()
            .id("schedule-working-hours")
            .test_support()
            .flex()
            .bg(self.palette.surface)
            .rounded_sm()
            .py_4()
            .when(desktop, |d| d.overflow_x_scroll().gap_4().px_6())
            .when(!desktop, |d| d.flex_wrap().gap_2().px_2());
        for (i, day) in [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ]
        .into_iter()
        .enumerate()
        {
            hours = hours.child(
                column()
                    .min_h(px(46.))
                    .gap_1()
                    .flex_1()
                    .min_w(px(if !desktop {
                        84.
                    } else if i < 5 {
                        100.
                    } else {
                        75.
                    }))
                    .when(!desktop, |d| d.text_xs())
                    .when(i >= 5, |d| d.text_color(self.palette.secondary))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(day))
                    .child(if i < 5 { "09:00 - 18:00" } else { "" }),
            );
        }
        body = body.child(hours).child(
            line()
                .gap_1()
                .when(desktop, |d| d.mt(px(40.)))
                .child(heading(format!("Time off {}", p.year)))
                .child(
                    self.personal_button("time-off-previous", "‹", PersonalEvent::Year(-1))
                        .ghost()
                        .accessibility_label("Previous year")
                        .disabled(p.year <= 1900 || self.settings.saving),
                )
                .child(
                    self.personal_button("time-off-next", "›", PersonalEvent::Year(1))
                        .ghost()
                        .accessibility_label("Next year")
                        .disabled(p.year >= 2100 || self.settings.saving),
                ),
        );
        let cells = |name: String,
                     dates: String,
                     days: String,
                     kind: &'static str,
                     button: Option<Button>| {
            let row = div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py(px(10.))
                .when(desktop, |d| d.min_w(px(560.)))
                .when(!desktop, |d| d.flex_wrap());
            let row = if button.is_some() {
                row.border_t_1().border_color(self.palette.outline)
            } else {
                row.text_color(self.palette.secondary)
            };
            let row = row
                .child(
                    div()
                        .when(desktop, |d| d.flex_1().min_w_0().truncate())
                        .child(name),
                )
                .child(div().when(desktop, |d| d.w(px(190.))).child(dates))
                .child(div().when(desktop, |d| d.w(px(48.))).child(days))
                .child(div().when(desktop, |d| d.w(px(122.))).child(kind));
            if let Some(button) = button {
                row.child(button)
            } else {
                row.child(div().w(px(78.)).child("Actions"))
            }
        };
        let mut table = column()
            .id("schedule-time-off-table")
            .test_support()
            .border_1()
            .border_color(self.palette.outline)
            .rounded_lg()
            .gap_0()
            .when(desktop, |d| {
                d.overflow_x_scroll().child(cells(
                    "Name".into(),
                    "Dates".into(),
                    "Days".into(),
                    "Type",
                    None,
                ))
            });
        let mut count = 0;
        for entry in &user.schedule.time_off {
            let year = |text: &str| {
                text.get(..4)
                    .and_then(|v| v.parse::<i32>().ok())
                    .unwrap_or(0)
            };
            if entry.removed || year(&entry.start_date) > p.year || year(&entry.end_date) < p.year {
                continue;
            }
            count += 1;
            let month_first = user.regional_preferences.date_format == "MONTH_FIRST";
            let id = entry.id;
            let run = self.on_event.clone();
            let remove = Button::new(SharedString::from(format!("remove-pto-{id}")))
                .label("Remove")
                .ghost()
                .w(px(78.))
                .accessibility_label(format!(
                    "Remove time off {} to {}",
                    entry.start_date, entry.end_date
                ))
                .disabled(self.settings.saving || p.retained.pending.is_some())
                .on_click(move |_, w, cx| {
                    if let Some(run) = &run {
                        run(&SettingsEvent::Personal(PersonalEvent::Remove(id)), w, cx);
                    }
                });
            table = table.child(cells(
                user.name.clone(),
                format!(
                    "{} – {}",
                    date(&entry.start_date, month_first),
                    date(&entry.end_date, month_first)
                ),
                if desktop {
                    entry.days.to_string()
                } else {
                    format!("{} days", entry.days)
                },
                "Personal time off",
                Some(remove),
            ));
        }
        if count == 0 {
            table = table.child(
                div()
                    .px_3()
                    .py_4()
                    .when(desktop, |d| {
                        d.border_t_1().border_color(self.palette.outline)
                    })
                    .text_color(self.palette.secondary)
                    .child("There is no Time off for this year."),
            );
        }
        body = body.child(table);
        if matches!(p.retained.pending, Some(PersonalEdit::RemoveTimeOff { .. })) {
            body = body.child(
                line()
                    .child(self.personal_button("pto-retry", "Retry", PersonalEvent::Retry))
                    .child(self.personal_button(
                        "pto-reload",
                        "Reload latest",
                        PersonalEvent::Discard,
                    )),
            );
        }
        body.child("Boardcraft counts inclusive Monday–Friday dates, without public-holiday deductions. Overlapping entries stay separate. Each entry is limited to 366 days. Up to 1,000 entries, including removed identities, are retained. Working hours are Boardcraft's fixed read-only baseline.")
    }

    pub(super) fn working(&self, width: Pixels) -> gpui_kit::Div {
        let desktop = self.desktop_focus.is_some();
        let columns = if !desktop || width <= px(700.) {
            1
        } else if width <= px(1100.) {
            2
        } else {
            4
        };
        let p = &self.settings.personal;
        let mut body = column()
            .child(
                heading("Working status")
                    .when(desktop, |d| d.text_size(px(32.)).line_height(px(40.))),
            )
            .child("Let everyone know your status")
            .child(self.personal_notice());
        let Some(user) = &p.user else { return body };
        let pending = matches!(p.retained.status, Some(PersonalEdit::WorkingStatus { .. }));
        let status = match &p.retained.status {
            Some(PersonalEdit::WorkingStatus { working_status, .. }) => working_status,
            _ => &user.working_status,
        };
        let rows: &[usize] = match columns {
            4 => &[4, 3, 1],
            2 => &[2, 2, 2, 2],
            _ => &[1; 8],
        };
        let symbols = [
            None,
            Some(IconName::House),
            Some(IconName::CirclePlus),
            Some(IconName::Coffee),
            Some(IconName::CircleMinus),
            Some(IconName::Cloud),
            Some(IconName::Heart),
            Some(IconName::Ban),
        ];
        let mut index = 0;
        let mut grid = column()
            .gap(px(if columns == 1 { 16. } else { 24. }))
            .mb_4();
        for &count in rows {
            let mut row = div()
                .flex()
                .min_w_0()
                .gap(px(if columns == 4 { 32. } else { 16. }));
            for i in 0..columns {
                let mut cell = line().flex_1().min_w_0();
                if i < count {
                    let (kind, label) = STATUSES[index];
                    let symbol = symbols[index].clone();
                    index += 1;
                    let run = self.on_event.clone();
                    cell = cell.child(
                        Radio::new(kind)
                            .label(label)
                            .checked(kind == status.kind)
                            .disabled(self.settings.saving || pending)
                            .on_click(move |_, w, cx| {
                                if let Some(run) = &run {
                                    run(
                                        &SettingsEvent::Personal(PersonalEvent::Status(
                                            kind.into(),
                                        )),
                                        w,
                                        cx,
                                    );
                                }
                            }),
                    );
                    if desktop {
                        cell = cell.children(symbol);
                    }
                }
                row = row.child(cell);
            }
            grid = grid.child(row);
        }
        body = body.child(grid);
        let disabled = status.kind == "IN_OFFICE" || self.settings.saving || pending;
        let caption = match (&status.start_date, &status.end_date) {
            (Some(a), Some(b)) => {
                let first = user.regional_preferences.date_format == "MONTH_FIRST";
                format!("{} – {}", date(a, first), date(b, first))
            }
            _ => "Choose dates (optional)".into(),
        };
        let run = self.on_event.clone();
        body = body
            .child(
                self.personal_button("working-dates", caption, PersonalEvent::Dates)
                    .when(desktop, |d| {
                        d.w(px(325.))
                            .max_w_full()
                            .h(px(42.))
                            .icon(IconName::Calendar)
                    })
                    .disabled(status.kind == "IN_OFFICE" || self.settings.saving || p.date_dialog),
            )
            .child(
                Checkbox::new("working-quiet")
                    .checked(status.disable_notifications_while_away)
                    .disabled(disabled)
                    .label("Disable email and mobile notifications while not in the office")
                    .on_click(move |value, w, cx| {
                        if let Some(run) = &run {
                            run(
                                &SettingsEvent::Personal(PersonalEvent::Quiet(*value)),
                                w,
                                cx,
                            )
                        }
                    }),
            );
        if !p.date_dialog && pending && !self.settings.saving {
            body=body.child("An unsaved working status is kept for this identity. Review it before retrying.")
            .child(line().child(self.personal_button("working-retry","Retry save",PersonalEvent::Retry))
                .child(self.personal_button("working-reload","Discard draft and reload",PersonalEvent::Discard)));
        }
        body.child(heading("User Activity Indication Control"))
            .child(Checkbox::new("working-online").label("Disable online indication (you also won't see if others are online)").disabled(true).checked(status.disable_online_indication))
            .child("Unavailable. Boardcraft does not currently have an online-presence service.")
            .child("Optional dates apply inclusively in your personal time zone. Outside those dates, your effective status is In the office. Opting out suppresses connected mobile alerts and email, not your inbox. It does not enable an unconfigured email or push service. Boardcraft keeps unsaved dates at their original revision until saved or explicitly discarded.")
    }

    pub(super) fn matrix(&self) -> gpui_kit::Div {
        let settings = &self.settings;
        let c = &settings.personal.channels;
        let mut body = column().child(
            line()
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("System Notifications"),
                )
                .child("In app")
                .child("Email"),
        );
        if !settings.draft.mentions {
            body=body.child("Your existing Mentions category is off. The fixed checkbox below does not turn it back on.");
        }
        let rows = [
            ("Communication", "Mentioned me", "in an update or reply", 1),
            ("", "Wrote an update", "on an item I own", 2),
            ("", "Campaigns", "notifications from Monday Campaigns", 0),
            ("", "Wrote an update", "on an item I’m subscribed to", 0),
            ("", "Replied", "to a thread I commented on or reacted to", 3),
            ("", "Replied", "to an update I wrote", 3),
            ("", "Reactions", "to my update", 4),
            ("Collaboration", "Assigned me", "to an item", 5),
            (
                "",
                "Invitations",
                "to workspace, board, doc, item, or team",
                0,
            ),
            ("", "Template changes", "by the template owner", 0),
            ("Requests", "Requests access", "to boards & dashboards", 0),
            ("", "Requests installation", "to install & purchase apps", 0),
            (
                "Automations",
                "Automations with a “notify” step",
                "this does not include “send an email” automations",
                6,
            ),
            (
                "",
                "Automation failures",
                "when automations don’t run as expected",
                0,
            ),
            (
                "",
                "Platform API",
                "custom notifications using the GraphQL API",
                0,
            ),
            ("Sign-ups", "Signed up", "after I have invited them", 0),
            ("", "Didn’t sign up", "after I have invited them", 0),
            (
                "Security",
                "Violation summaries",
                "for breaching DLP policies",
                0,
            ),
            (
                "",
                "File has been deleted",
                "for breaching data policies",
                0,
            ),
            (
                "",
                "Update has been deleted or redacted",
                "for breaching data policies",
                0,
            ),
            (
                "Agents",
                "Agent gains or loses access",
                "to boards, docs and other content you own",
                0,
            ),
        ];
        for (index, (group, label, detail, key)) in rows.into_iter().enumerate() {
            if !group.is_empty() {
                body = body.child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child(group));
            }
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .border_b_1()
                .border_color(self.palette.outline)
                .child(
                    column()
                        .flex_1()
                        .gap_1()
                        .child(label)
                        .child(
                            div()
                                .text_xs()
                                .text_color(self.palette.secondary)
                                .child(detail),
                        )
                        .when(key == 0, |d| d.child(div().text_xs().child("Unavailable"))),
                );
            for email in [false, true] {
                let mut channels = c.clone();
                let toggle = match (key, email) {
                    (1, true) => Some(&mut channels.mention_email),
                    (2, false) => Some(&mut channels.owned_item_update_in_app),
                    (2, true) => Some(&mut channels.owned_item_update_email),
                    (3, false) => Some(&mut channels.reply_in_app),
                    (3, true) => Some(&mut channels.reply_email),
                    (4, false) => Some(&mut channels.reaction_in_app),
                    (5, false) => Some(&mut channels.assignment_in_app),
                    (5, true) => Some(&mut channels.assignment_email),
                    (6, false) => Some(&mut channels.automation_in_app),
                    (6, true) => Some(&mut channels.automation_email),
                    _ => None,
                };
                let disabled =
                    toggle.is_none() || settings.saving || settings.notifications_loading;
                let checked = if let Some(v) = toggle {
                    let current = *v;
                    *v = !current;
                    current
                } else {
                    key == 1 && !email
                };
                let run = self.on_event.clone();
                let channel = if email { "Email" } else { "In app" };
                row = row.child(
                    div().w(px(44.)).flex().justify_center().child(
                        Checkbox::new(SharedString::from(format!("channel-{index}-{email}")))
                            .checked(checked)
                            .disabled(disabled)
                            .accessibility_label(format!("{label} {detail} — {channel}"))
                            .on_click(move |_, w, cx| {
                                if let Some(run) = &run {
                                    run(
                                        &SettingsEvent::Personal(PersonalEvent::Channels(
                                            channels.clone(),
                                        )),
                                        w,
                                        cx,
                                    );
                                }
                            }),
                    ),
                );
            }
            body = body.child(row);
        }
        body.child("Both Replied rows share the same setting. Mentions stay checked and reaction email is unavailable. Existing category gates apply to each channel. Email choices also require the email switch above.")
            .child(self.personal_button("notification-muted","Muted Boards / 0",PersonalEvent::Muted))
            .when(settings.personal.muted,|d|d.child("Personal board muting is unavailable. No boards have been muted."))
    }
}
