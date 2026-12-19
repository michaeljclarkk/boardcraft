use super::*;
use crate::settings;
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
fn days(tx: &mut Transaction<'_>, a: &str, b: &str) -> FieldResult<i32> {
    let err = || invalid("Choose dates from 1900–2100 with no more than 366 inclusive days.");
    if !valid_date(a) || !valid_date(b) || a > b || a < "1900-01-01" || b > "2100-12-31" {
        return Err(err());
    }
    let r=tx.query_one("SELECT $2::text::date-$1::text::date,count(*)::int FROM generate_series(0,least(365,$2::text::date-$1::text::date)) AS d WHERE extract(isodow from $1::text::date+d)<=5",&[&a,&b]).map_err(|_|err())?;
    if r.get::<_, i32>(0) >= 366 {
        return Err(err());
    }
    Ok(r.get(1))
}
fn load(tx: &mut Transaction<'_>, id: Uuid) -> FieldResult<ProfileUser> {
    let p = settings::profile(tx, id).map_err(|s| status_error(s.into()))?;
    let n = settings::notification_settings(tx, id).map_err(|s| status_error(s.into()))?;
    let r=tx.query_one("SELECT p.display_name,p.time_zone,p.week_start,p.date_format,p.time_format,p.time_off::text,p.working_status::text,n.channels::text,(now() AT TIME ZONE p.time_zone)::date::text FROM personal_profiles p JOIN account_notification_preferences n ON n.account_id=p.account_id WHERE p.account_id=$1",&[&id]).map_err(|_|internal())?;
    let channels: Value = serde_json::from_str(r.get(7)).map_err(|_| internal())?;
    let flag = |k: &str, default| channels[k].as_bool().unwrap_or(default);
    let working_status: UserWorkingStatus = if r.get::<_, &str>(6) == "{}" {
        UserWorkingStatus {
            kind: UserWorkingStatusKind::InOffice,
            start_date: None,
            end_date: None,
            disable_online_indication: false,
            disable_notifications_while_away: false,
        }
    } else {
        serde_json::from_str(r.get(6)).map_err(|_| internal())?
    };
    let today: &str = r.get(8);
    let effective_working_status = match (&working_status.start_date, &working_status.end_date) {
        (None, None) => working_status.kind,
        (Some(a), Some(b)) if a.as_str() <= today && today <= b.as_str() => working_status.kind,
        _ => UserWorkingStatusKind::InOffice,
    };
    let (time_zones, time_zone_offsets) = tx
        .query(
            "SELECT DISTINCT name, (extract(epoch FROM utc_offset)/60)::int
         FROM pg_timezone_names WHERE (name LIKE '%/%' OR name='UTC')
         AND name NOT LIKE 'posix/%' AND name NOT LIKE 'right/%' ORDER BY name",
            &[],
        )
        .map_err(|_| internal())?
        .into_iter()
        .map(|v| (v.get::<_, String>(0), v.get::<_, i32>(1)))
        .unzip();
    Ok(ProfileUser {
        time_zones,
        time_zone_offsets,
        current_year: today[..4].parse().map_err(|_| internal())?,
        email_status: notices::email_settings().status,
        id: id.to_string(),
        name: r.get::<_, Option<String>>(0).unwrap_or(p.name),
        email: n.email,
        revision: i32_revision(n.revision + p.revision)?,
        profile: UserProfile {
            title: p.title,
            phone: p.phone,
            mobile_phone: p.mobile_phone,
            location: p.location,
            birthday: p.birthday,
            work_anniversary: p.work_anniversary,
            avatar_data_url: p.avatar_data_url,
        },
        regional_preferences: UserRegionalPreferences {
            time_zone: r.get(1),
            week_start: if r.get::<_, &str>(2) == "sunday" {
                UserWeekStart::Sunday
            } else {
                UserWeekStart::Monday
            },
            date_format: if r.get::<_, &str>(3) == "MONTH_FIRST" {
                UserDateFormat::MonthFirst
            } else {
                UserDateFormat::DayFirst
            },
            time_format: if r.get::<_, &str>(4) == "TWELVE_HOUR" {
                UserTimeFormat::TwelveHour
            } else {
                UserTimeFormat::TwentyFourHour
            },
            language: UserLanguage::English,
        },
        notification_preferences: NotificationPreferences {
            email_enabled: n.email_enabled,
            push_enabled: n.push_enabled,
            mentions: n.mentions,
            assignments: n.assignments,
            replies: n.replies,
            reactions: n.reactions,
            automations: n.automations,
        },
        notification_channels: UserNotificationChannels {
            mention_in_app: true,
            mention_email: flag("mention_email", true),
            assignment_in_app: flag("assignment_in_app", true),
            assignment_email: flag("assignment_email", true),
            reply_in_app: flag("reply_in_app", true),
            reply_email: flag("reply_email", true),
            reaction_in_app: flag("reaction_in_app", true),
            reaction_email: false,
            automation_in_app: flag("automation_in_app", true),
            automation_email: flag("automation_email", true),
            owned_item_update_in_app: flag("owned_item_update_in_app", false),
            owned_item_update_email: flag("owned_item_update_email", false),
        },
        schedule: UserSchedule {
            time_off: serde_json::from_str(r.get(5)).map_err(|_| internal())?,
        },
        working_status,
        effective_working_status,
    })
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
    tx.execute(
        "INSERT INTO personal_profiles(account_id) VALUES($1) ON CONFLICT DO NOTHING",
        &[&id],
    )
    .map_err(|_| internal())?;
    tx.query_one(
        "SELECT FROM personal_profiles WHERE account_id=$1 FOR UPDATE",
        &[&id],
    )
    .map_err(|_| internal())?;
    let prefs = settings::notification_settings(&mut tx, id).map_err(|s| status_error(s.into()))?;
    tx.query_one(
        "SELECT FROM account_notification_preferences WHERE account_id=$1 FOR UPDATE",
        &[&id],
    )
    .map_err(|_| internal())?;
    if let Some(edit) = edit {
        let mut u = load(&mut tx, id)?;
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
        if revision != u.revision {
            return Err(FieldError::new(
                "Personal settings changed. Reload and try again.",
                graphql_value!({"http":409,"code":"CONFLICT"}),
            ));
        }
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
                tx.execute("UPDATE personal_profiles SET display_name=$2,title=$3,phone=$4,mobile_phone=$5,location=$6,birthday=$7::text::date,work_anniversary=$8::text::date,avatar_data_url=$9,revision=revision+1,updated_at=now() WHERE account_id=$1",
                    &[&id,&name,&clean(p.title,160)?,&clean(p.phone,80)?,&clean(p.mobile_phone,80)?,&clean(p.location,500)?,&p.birthday,&p.work_anniversary,&avatar]).map_err(|_|invalid("Choose valid personal information."))?;
                tx.execute("UPDATE account_notification_preferences SET email=$2,updated_at=now() WHERE account_id=$1",&[&id,&email]).map_err(|_|internal())?;
            }
            Edit::Regional(e) => {
                let p = e.regional_preferences;
                let zone = p.time_zone.trim();
                if !u.time_zones.iter().any(|z| z == zone) {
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
                tx.execute("UPDATE personal_profiles SET time_zone=$2,date_format=$3,time_format=$4,week_start=$5,revision=revision+1,updated_at=now() WHERE account_id=$1",&[&id,&zone,&date,&time,&week]).map_err(|_|internal())?;
                tx.execute(
                    "INSERT INTO personal_users(id, revision, date_format, time_format)
                     VALUES ($1, 1, lower($2), lower($3))
                     ON CONFLICT (id) DO UPDATE SET revision=personal_users.revision+1,
                     date_format=excluded.date_format, time_format=excluded.time_format",
                    &[&id, &date, &time],
                )
                .map_err(|_| internal())?;
            }
            Edit::Status(e) => {
                let mut status: UserWorkingStatus = e.working_status.into();
                if status.disable_online_indication {
                    return Err(invalid("Online indication is unavailable."));
                }
                match (&status.start_date, &status.end_date) {
                    (Some(a), Some(b)) => {
                        days(&mut tx, a, b)?;
                    }
                    (None, None) => {}
                    _ => return Err(invalid("Choose both a start and end date.")),
                }
                if status.kind == UserWorkingStatusKind::InOffice {
                    status.start_date = None;
                    status.end_date = None;
                    status.disable_notifications_while_away = false
                }
                tx.execute("UPDATE personal_profiles SET working_status=$2::text::jsonb,revision=revision+1,updated_at=now() WHERE account_id=$1",&[&id,&serde_json::to_string(&status).map_err(|_|internal())?]).map_err(|_|internal())?;
            }
            Edit::Add(_) | Edit::Remove(_) => {
                let entries = &mut u.schedule.time_off;
                match edit {
                    Edit::Add(e) => {
                        if e.id.is_nil() || entries.len() >= 1000 {
                            return Err(bad_input());
                        }
                        let days = days(&mut tx, &e.start_date, &e.end_date)?;
                        entries.push(UserTimeOff {
                            id: e.id,
                            start_date: e.start_date,
                            end_date: e.end_date,
                            days,
                            removed: false,
                        });
                    }
                    Edit::Remove(e) => {
                        entries
                            .iter_mut()
                            .find(|t| t.id == e.id)
                            .ok_or_else(|| status_error(404u16.into()))?
                            .removed = true
                    }
                    _ => unreachable!(),
                }
                tx.execute("UPDATE personal_profiles SET time_off=$2::text::jsonb,revision=revision+1,updated_at=now() WHERE account_id=$1",&[&id,&serde_json::to_string(entries).map_err(|_|internal())?]).map_err(|_|internal())?;
            }
            Edit::Channels(_) | Edit::Preferences(_) => {
                let (email, n) = match edit {
                    Edit::Channels(e) => {
                        let channels: UserNotificationChannels = e.notification_channels.into();
                        if !channels.mention_in_app || channels.reaction_email {
                            return Err(invalid(
                                "Mentions are required in-app and reaction email is unavailable.",
                            ));
                        }
                        tx.execute("UPDATE account_notification_preferences SET channels=$2::text::jsonb WHERE account_id=$1",&[&id,&serde_json::to_string(&channels).map_err(|_|internal())?]).map_err(|_|internal())?;
                        (e.email, e.notification_preferences)
                    }
                    Edit::Preferences(e) => (e.email, e.notification_preferences),
                    _ => unreachable!(),
                };
                let mut data = serde_json::to_value(NotificationPreferences::from(n))
                    .map_err(|_| internal())?;
                data["expected_revision"] = serde_json::json!(prefs.revision);
                data["email"] = serde_json::json!(email);
                settings::save_notification_settings(
                    &mut tx,
                    id,
                    serde_json::from_value(data).map_err(|_| bad_input())?,
                )
                .map_err(|s| status_error(s.into()))?;
            }
        }
    }
    let u = load(&mut tx, id)?;
    tx.commit().map_err(|_| internal())?;
    if notify {
        c.hub.publish_profile_title(id);
    }
    Ok(u)
}
