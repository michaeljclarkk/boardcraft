use super::*;
use crate::settings;
use boardcraft_account::profile as account_profile;
use boardcraft_account::settings as account_settings;
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject};
use serde::{Deserialize, Serialize};

// The wire input and accepted value have the same fields, but separate GraphQL names.
macro_rules! section {
    ($out:ident,$input:ident,$($field:ident:$ty:ty),+ $(,)?)=>{
        #[derive(GraphQLObject,Deserialize,Serialize,Clone)]
        pub(super) struct $out {$(pub(super) $field:$ty),+}
        #[derive(GraphQLInputObject)]
        pub(super) struct $input {$($field:$ty),+}
        impl From<$input> for $out{
            fn from(v:$input)->Self{Self{$($field:v.$field),+}}
        }
    }
}
#[derive(GraphQLEnum, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum UserDateFormat {
    DayFirst,
    MonthFirst,
}
#[derive(GraphQLEnum, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum UserTimeFormat {
    TwelveHour,
    TwentyFourHour,
}
#[derive(GraphQLEnum, Copy, Clone, Serialize, Deserialize)]
pub(super) enum UserWeekStart {
    Monday,
    Sunday,
}
#[derive(GraphQLEnum, Copy, Clone, Serialize, Deserialize)]
pub(super) enum UserLanguage {
    English,
}
#[derive(GraphQLEnum, Copy, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum UserWorkingStatusKind {
    InOffice,
    WorkingFromHome,
    OutSick,
    OnBreak,
    OutOfOffice,
    WorkingOutside,
    FamilyTime,
    DoNotDisturb,
}
section!(UserProfile,UserProfileInput,title:Option<String>,phone:Option<String>,mobile_phone:Option<String>,location:Option<String>,birthday:Option<String>,work_anniversary:Option<String>,avatar_data_url:Option<String>);
section!(UserRegionalPreferences,UserRegionalPreferencesInput,time_zone:String,date_format:UserDateFormat,time_format:UserTimeFormat,week_start:UserWeekStart,language:UserLanguage);
section!(UserWorkingStatus,UserWorkingStatusInput,kind:UserWorkingStatusKind,start_date:Option<String>,end_date:Option<String>,disable_notifications_while_away:bool,disable_online_indication:bool);
section!(NotificationPreferences,NotificationPreferencesInput,push_enabled:bool,email_enabled:bool,mentions:bool,assignments:bool,replies:bool,reactions:bool,automations:bool);
section!(UserNotificationChannels,UserNotificationChannelsInput,mention_in_app:bool,mention_email:bool,assignment_in_app:bool,assignment_email:bool,reply_in_app:bool,reply_email:bool,reaction_in_app:bool,reaction_email:bool,automation_in_app:bool,automation_email:bool,owned_item_update_in_app:bool,owned_item_update_email:bool);

#[derive(GraphQLObject, Serialize, Deserialize)]
struct UserTimeOff {
    id: Uuid,
    start_date: String,
    end_date: String,
    days: i32,
    removed: bool,
}
#[derive(GraphQLObject)]
struct UserSchedule {
    time_off: Vec<UserTimeOff>,
}
#[derive(GraphQLObject)]
pub(super) struct ProfileUser {
    time_zones: Vec<String>,
    time_zone_offsets: Vec<i32>,
    current_year: i32,
    email_status: String,
    id: String,
    name: String,
    email: Option<String>,
    revision: i32,
    profile: UserProfile,
    regional_preferences: UserRegionalPreferences,
    notification_preferences: NotificationPreferences,
    notification_channels: UserNotificationChannels,
    schedule: UserSchedule,
    working_status: UserWorkingStatus,
    effective_working_status: UserWorkingStatusKind,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveUserProfileInput {
    expected_revision: i32,
    name: String,
    email: Option<String>,
    profile: UserProfileInput,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveUserRegionalPreferencesInput {
    expected_revision: i32,
    regional_preferences: UserRegionalPreferencesInput,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveUserWorkingStatusInput {
    expected_revision: i32,
    working_status: UserWorkingStatusInput,
}
#[derive(GraphQLInputObject)]
pub(super) struct AddUserTimeOffInput {
    expected_revision: i32,
    id: Uuid,
    start_date: String,
    end_date: String,
}
#[derive(GraphQLInputObject)]
pub(super) struct RemoveUserTimeOffInput {
    expected_revision: i32,
    id: Uuid,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveNotificationPreferencesInput {
    expected_revision: i32,
    email: Option<String>,
    notification_preferences: NotificationPreferencesInput,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveUserNotificationChannelsInput {
    expected_revision: i32,
    email: Option<String>,
    notification_preferences: NotificationPreferencesInput,
    notification_channels: UserNotificationChannelsInput,
}
pub(super) enum Edit {
    Profile(SaveUserProfileInput),
    Regional(SaveUserRegionalPreferencesInput),
    Status(SaveUserWorkingStatusInput),
    Add(AddUserTimeOffInput),
    Remove(RemoveUserTimeOffInput),
    Preferences(SaveNotificationPreferencesInput),
    Channels(SaveUserNotificationChannelsInput),
}
fn invalid(message: &str) -> FieldError {
    FieldError::new(
        message.to_string(),
        graphql_value!({"http":422,"code":"VALIDATION"}),
    )
}
fn clean(s: Option<String>, limit: usize) -> FieldResult<Option<String>> {
    let Some(s) = s else { return Ok(None) };
    let s = s.trim();
    if s.chars().any(char::is_control) || s.encode_utf16().count() > limit {
        return Err(invalid(
            "Choose a shorter value without control characters.",
        ));
    }
    Ok((!s.is_empty()).then(|| s.to_owned()))
}
fn valid_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 4 | 7) {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}
fn conflict() -> FieldError {
    FieldError::new(
        "Personal settings changed. Reload and try again.",
        graphql_value!({"http":409,"code":"CONFLICT"}),
    )
}

fn load_error(error: account_profile::Error) -> FieldError {
    match error {
        account_profile::Error::NotFound => status_error(404u16.into()),
        account_profile::Error::Unavailable => status_error(503u16.into()),
        _ => internal(),
    }
}

fn working_kind(kind: &str) -> Option<UserWorkingStatusKind> {
    Some(match kind {
        "IN_OFFICE" => UserWorkingStatusKind::InOffice,
        "WORKING_FROM_HOME" => UserWorkingStatusKind::WorkingFromHome,
        "OUT_SICK" => UserWorkingStatusKind::OutSick,
        "ON_BREAK" => UserWorkingStatusKind::OnBreak,
        "OUT_OF_OFFICE" => UserWorkingStatusKind::OutOfOffice,
        "WORKING_OUTSIDE" => UserWorkingStatusKind::WorkingOutside,
        "FAMILY_TIME" => UserWorkingStatusKind::FamilyTime,
        "DO_NOT_DISTURB" => UserWorkingStatusKind::DoNotDisturb,
        _ => return None,
    })
}

fn profile_user(record: &account_profile::PersonalRecord) -> FieldResult<ProfileUser> {
    let today = record.today.as_str();
    let working_status = UserWorkingStatus {
        kind: working_kind(&record.working_status.kind).ok_or_else(internal)?,
        start_date: record.working_status.start_date.clone(),
        end_date: record.working_status.end_date.clone(),
        disable_notifications_while_away: record.working_status.disable_notifications_while_away,
        disable_online_indication: record.working_status.disable_online_indication,
    };
    let effective_working_status = match (&working_status.start_date, &working_status.end_date) {
        (None, None) => working_status.kind,
        (Some(a), Some(b)) if a.as_str() <= today && today <= b.as_str() => working_status.kind,
        _ => UserWorkingStatusKind::InOffice,
    };
    let time_zones = record.time_zones.iter().map(|z| z.name.clone()).collect();
    let time_zone_offsets = record.time_zones.iter().map(|z| z.offset_minutes).collect();
    Ok(ProfileUser {
        time_zones,
        time_zone_offsets,
        current_year: today[..4].parse().map_err(|_| internal())?,
        email_status: notices::email_settings().status,
        id: record.profile.id.to_string(),
        name: record
            .display_name
            .clone()
            .unwrap_or_else(|| record.profile.name.clone()),
        email: record.notification.email.clone(),
        revision: i32_revision(record.notification.revision + record.profile.revision)?,
        profile: UserProfile {
            title: record.profile.title.clone(),
            phone: record.profile.phone.clone(),
            mobile_phone: record.profile.mobile_phone.clone(),
            location: record.profile.location.clone(),
            birthday: record.profile.birthday.clone(),
            work_anniversary: record.profile.work_anniversary.clone(),
            avatar_data_url: record.profile.avatar_data_url.clone(),
        },
        regional_preferences: UserRegionalPreferences {
            time_zone: record.time_zone.clone(),
            week_start: if record.week_start == "sunday" {
                UserWeekStart::Sunday
            } else {
                UserWeekStart::Monday
            },
            date_format: if record.date_format == "MONTH_FIRST" {
                UserDateFormat::MonthFirst
            } else {
                UserDateFormat::DayFirst
            },
            time_format: if record.time_format == "TWELVE_HOUR" {
                UserTimeFormat::TwelveHour
            } else {
                UserTimeFormat::TwentyFourHour
            },
            language: UserLanguage::English,
        },
        notification_preferences: NotificationPreferences {
            email_enabled: record.notification.preferences.email_enabled,
            push_enabled: record.notification.preferences.push_enabled,
            mentions: record.notification.preferences.mentions,
            assignments: record.notification.preferences.assignments,
            replies: record.notification.preferences.replies,
            reactions: record.notification.preferences.reactions,
            automations: record.notification.preferences.automations,
        },
        notification_channels: UserNotificationChannels {
            mention_in_app: record.channels.mention_in_app,
            mention_email: record.channels.mention_email,
            assignment_in_app: record.channels.assignment_in_app,
            assignment_email: record.channels.assignment_email,
            reply_in_app: record.channels.reply_in_app,
            reply_email: record.channels.reply_email,
            reaction_in_app: record.channels.reaction_in_app,
            reaction_email: record.channels.reaction_email,
            automation_in_app: record.channels.automation_in_app,
            automation_email: record.channels.automation_email,
            owned_item_update_in_app: record.channels.owned_item_update_in_app,
            owned_item_update_email: record.channels.owned_item_update_email,
        },
        schedule: UserSchedule {
            time_off: record
                .time_off
                .iter()
                .map(|entry| UserTimeOff {
                    id: entry.id,
                    start_date: entry.start_date.clone(),
                    end_date: entry.end_date.clone(),
                    days: entry.days,
                    removed: entry.removed,
                })
                .collect(),
        },
        working_status,
        effective_working_status,
    })
}

fn load(tx: &mut Transaction<'_>, id: Uuid) -> FieldResult<ProfileUser> {
    let record = account_profile::load(tx, id).map_err(load_error)?;
    profile_user(&record)
}

pub(super) fn personal(c: &GraphqlContext, edit: Option<Edit>) -> FieldResult<ProfileUser> {
    if c.mode == Mode::Scoped {
        return Err(status_error(403u16.into()));
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    let actor = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    let notify = matches!(&edit, Some(Edit::Preferences(_) | Edit::Channels(_)));
    let id = actor.id;
    let current = account_profile::lock(&mut tx, id).map_err(load_error)?;
    if let Some(edit) = edit {
        let u = profile_user(&current)?;
        let revision = match &edit {
            Edit::Add(e) => {
                if let Some(t) = u.schedule.time_off.iter().find(|t| t.id == e.id) {
                    if t.start_date != e.start_date || t.end_date != e.end_date {
                        return Err(status_error(409u16.into()));
                    }
                    return Ok(u);
                }
                e.expected_revision
            }
            Edit::Remove(e) => {
                if u.schedule
                    .time_off
                    .iter()
                    .any(|t| t.id == e.id && t.removed)
                {
                    return Ok(u);
                }
                e.expected_revision
            }
            Edit::Profile(e) => e.expected_revision,
            Edit::Status(e) => e.expected_revision,
            Edit::Regional(e) => e.expected_revision,
            Edit::Preferences(e) => e.expected_revision,
            Edit::Channels(e) => e.expected_revision,
        };
        account_profile::require_revision(&mut tx, id, i64::from(revision)).map_err(|error| {
            match error {
                account_profile::Error::Conflict => conflict(),
                _ => internal(),
            }
        })?;
        match edit {
            Edit::Profile(e) => {
                let p = e.profile;
                let name = clean(Some(e.name), 160)?
                    .ok_or_else(|| invalid("Enter a name of 1–160 characters."))?;
                let email = settings::email(e.email)
                    .map_err(|_| invalid("Choose a valid email address."))?;
                let avatar = clean(p.avatar_data_url, 175000)?;
                if let Some(s) = &avatar {
                    use base64::Engine;
                    let error = || invalid("Choose a PNG up to 256 × 256 pixels and 128 KB.");
                    let b = base64::engine::general_purpose::STANDARD
                        .decode(s.strip_prefix("data:image/png;base64,").ok_or_else(error)?)
                        .map_err(|_| error())?;
                    if !(57..=131072).contains(&b.len())
                        || !b.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR")
                        || !b.ends_with(b"IEND\xaeB`\x82")
                        || ![16, 20].into_iter().all(|i| {
                            (1..=256).contains(&u32::from_be_bytes(b[i..i + 4].try_into().unwrap()))
                        })
                    {
                        return Err(error());
                    }
                }
                if [&p.birthday, &p.work_anniversary]
                    .into_iter()
                    .flatten()
                    .any(|s| !valid_date(s))
                {
                    return Err(invalid("Choose a valid date."));
                }
                account_profile::save_profile(
                    &mut tx,
                    id,
                    account_profile::ProfileEdit {
                        expected_revision: i64::from(e.expected_revision),
                        name,
                        email,
                        title: clean(p.title, 160)?,
                        phone: clean(p.phone, 80)?,
                        mobile_phone: clean(p.mobile_phone, 80)?,
                        location: clean(p.location, 500)?,
                        birthday: p.birthday,
                        work_anniversary: p.work_anniversary,
                        avatar_data_url: avatar,
                    },
                )
                .map_err(|error| match error {
                    account_profile::Error::Invalid => {
                        invalid("Choose valid personal information.")
                    }
                    account_profile::Error::Conflict => conflict(),
                    _ => internal(),
                })?;
            }
            Edit::Regional(e) => {
                let p = e.regional_preferences;
                let zone = p.time_zone.trim().to_owned();
                if !u.time_zones.iter().any(|z| z == &zone) {
                    return Err(invalid("Choose a valid time zone."));
                }
                let date = match p.date_format {
                    UserDateFormat::DayFirst => "DAY_FIRST",
                    UserDateFormat::MonthFirst => "MONTH_FIRST",
                };
                let time = match p.time_format {
                    UserTimeFormat::TwelveHour => "TWELVE_HOUR",
                    UserTimeFormat::TwentyFourHour => "TWENTY_FOUR_HOUR",
                };
                let week = match p.week_start {
                    UserWeekStart::Monday => "monday",
                    UserWeekStart::Sunday => "sunday",
                };
                account_profile::save_regional(
                    &mut tx,
                    id,
                    account_profile::RegionalEdit {
                        expected_revision: i64::from(e.expected_revision),
                        time_zone: zone,
                        date_format: date.into(),
                        time_format: time.into(),
                        week_start: week.into(),
                    },
                )
                .map_err(|error| match error {
                    account_profile::Error::Invalid => invalid("Choose a valid time zone."),
                    account_profile::Error::Conflict => conflict(),
                    _ => internal(),
                })?;
            }
            Edit::Status(e) => {
                let mut status: UserWorkingStatus = e.working_status.into();
                if status.disable_online_indication {
                    return Err(invalid("Online indication is unavailable."));
                }
                match (&status.start_date, &status.end_date) {
                    (Some(a), Some(b)) => {
                        account_profile::weekdays(&mut tx, a, b).map_err(|_| {
                            invalid(
                                "Choose dates from 1900–2100 with no more than 366 inclusive days.",
                            )
                        })?;
                    }
                    (None, None) => {}
                    _ => return Err(invalid("Choose both a start and end date.")),
                }
                if status.kind == UserWorkingStatusKind::InOffice {
                    status.start_date = None;
                    status.end_date = None;
                    status.disable_notifications_while_away = false
                }
                let kind = match status.kind {
                    UserWorkingStatusKind::InOffice => "IN_OFFICE",
                    UserWorkingStatusKind::WorkingFromHome => "WORKING_FROM_HOME",
                    UserWorkingStatusKind::OutSick => "OUT_SICK",
                    UserWorkingStatusKind::OnBreak => "ON_BREAK",
                    UserWorkingStatusKind::OutOfOffice => "OUT_OF_OFFICE",
                    UserWorkingStatusKind::WorkingOutside => "WORKING_OUTSIDE",
                    UserWorkingStatusKind::FamilyTime => "FAMILY_TIME",
                    UserWorkingStatusKind::DoNotDisturb => "DO_NOT_DISTURB",
                };
                account_profile::save_working_status(
                    &mut tx,
                    id,
                    account_profile::WorkingStatusEdit {
                        expected_revision: i64::from(e.expected_revision),
                        working_status: account_profile::WorkingStatus {
                            kind: kind.into(),
                            start_date: status.start_date,
                            end_date: status.end_date,
                            disable_notifications_while_away: status
                                .disable_notifications_while_away,
                            disable_online_indication: status.disable_online_indication,
                        },
                    },
                )
                .map_err(|error| match error {
                    account_profile::Error::Invalid => {
                        invalid("Choose dates from 1900–2100 with no more than 366 inclusive days.")
                    }
                    account_profile::Error::Conflict => conflict(),
                    _ => internal(),
                })?;
            }
            Edit::Add(_) | Edit::Remove(_) => match edit {
                Edit::Add(e) => {
                    if e.id.is_nil() || u.schedule.time_off.len() >= 1000 {
                        return Err(bad_input());
                    }
                    account_profile::weekdays(&mut tx, &e.start_date, &e.end_date).map_err(
                        |_| {
                            invalid(
                                "Choose dates from 1900–2100 with no more than 366 inclusive days.",
                            )
                        },
                    )?;
                    account_profile::add_time_off(
                        &mut tx,
                        id,
                        account_profile::AddTimeOffEdit {
                            expected_revision: i64::from(e.expected_revision),
                            id: e.id,
                            start_date: e.start_date,
                            end_date: e.end_date,
                        },
                    )
                    .map_err(|error| match error {
                        account_profile::Error::TimeOffConflict => status_error(409u16.into()),
                        account_profile::Error::Conflict => conflict(),
                        account_profile::Error::Invalid => invalid(
                            "Choose dates from 1900–2100 with no more than 366 inclusive days.",
                        ),
                        account_profile::Error::NotFound => status_error(404u16.into()),
                        account_profile::Error::Unavailable => internal(),
                    })?;
                }
                Edit::Remove(e) => {
                    account_profile::remove_time_off(
                        &mut tx,
                        id,
                        account_profile::RemoveTimeOffEdit {
                            expected_revision: i64::from(e.expected_revision),
                            id: e.id,
                        },
                    )
                    .map_err(|error| match error {
                        account_profile::Error::NotFound => status_error(404u16.into()),
                        account_profile::Error::Conflict => conflict(),
                        _ => internal(),
                    })?;
                }
                _ => unreachable!(),
            },
            Edit::Channels(_) | Edit::Preferences(_) => {
                let (email, n) = match edit {
                    Edit::Channels(e) => {
                        let channels: UserNotificationChannels = e.notification_channels.into();
                        if !channels.mention_in_app || channels.reaction_email {
                            return Err(invalid(
                                "Mentions are required in-app and reaction email is unavailable.",
                            ));
                        }
                        let saved_channels = account_settings::NotificationChannels {
                            mention_in_app: channels.mention_in_app,
                            mention_email: channels.mention_email,
                            assignment_in_app: channels.assignment_in_app,
                            assignment_email: channels.assignment_email,
                            reply_in_app: channels.reply_in_app,
                            reply_email: channels.reply_email,
                            reaction_in_app: channels.reaction_in_app,
                            reaction_email: channels.reaction_email,
                            automation_in_app: channels.automation_in_app,
                            automation_email: channels.automation_email,
                            owned_item_update_in_app: channels.owned_item_update_in_app,
                            owned_item_update_email: channels.owned_item_update_email,
                        };
                        account_settings::save_notification_channels(
                            &mut tx,
                            id,
                            &saved_channels,
                        )
                        .map_err(|error| match error {
                            account_settings::Error::Invalid => invalid(
                                "Mentions are required in-app and reaction email is unavailable.",
                            ),
                            _ => internal(),
                        })?;
                        (e.email, e.notification_preferences)
                    }
                    Edit::Preferences(e) => (e.email, e.notification_preferences),
                    _ => unreachable!(),
                };
                let preferences = NotificationPreferences::from(n);
                account_settings::save_notification_settings(
                    &mut tx,
                    id,
                    account_settings::NotificationEdit {
                        expected_revision: current.notification.revision,
                        email,
                        preferences: account_settings::NotificationPreferences {
                            push_enabled: preferences.push_enabled,
                            email_enabled: preferences.email_enabled,
                            mentions: preferences.mentions,
                            assignments: preferences.assignments,
                            replies: preferences.replies,
                            reactions: preferences.reactions,
                            automations: preferences.automations,
                        },
                    },
                )
                .map_err(|error| match error {
                    account_settings::Error::Invalid => status_error(422u16.into()),
                    account_settings::Error::Conflict => status_error(409u16.into()),
                    account_settings::Error::NotFound => status_error(404u16.into()),
                    account_settings::Error::Unavailable => status_error(503u16.into()),
                })?;
            }
        }
        let u = load(&mut tx, id)?;
        tx.commit().map_err(|_| internal())?;
        if notify {
            c.hub.publish_profile_title(id);
        }
        Ok(u)
    } else {
        let u = profile_user(&current)?;
        tx.commit().map_err(|_| internal())?;
        Ok(u)
    }
}
