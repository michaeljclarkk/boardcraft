//! The account's personal profile and preferences: display details, regional
//! presentation, working status, time off and notification choices.
//!
//! Combined saves compare against the sum of the profile and notification
//! revisions, which is the revision the personal-settings page accepted. The
//! server keeps the GraphQL wire mapping and status messages.
use crate::settings::{self, NotificationChannels, NotificationRecord, ProfileRecord};
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Conflict,
    /// A time-off entry with this id already has different dates.
    TimeOffConflict,
    NotFound,
    Unavailable,
}

impl From<settings::Error> for Error {
    fn from(error: settings::Error) -> Self {
        match error {
            settings::Error::Invalid => Self::Invalid,
            settings::Error::Conflict => Self::Conflict,
            settings::Error::NotFound => Self::NotFound,
            settings::Error::Unavailable => Self::Unavailable,
        }
    }
}

fn unavailable<E>(operation: &'static str) -> impl FnOnce(E) -> Error {
    move |_| {
        log::error!("account {operation} unavailable");
        Error::Unavailable
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeZone {
    pub name: String,
    pub offset_minutes: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeOff {
    pub id: Uuid,
    pub start_date: String,
    pub end_date: String,
    pub days: i32,
    pub removed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingStatus {
    pub kind: String,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub disable_notifications_while_away: bool,
    pub disable_online_indication: bool,
}

impl Default for WorkingStatus {
    fn default() -> Self {
        Self {
            kind: "IN_OFFICE".into(),
            start_date: None,
            end_date: None,
            disable_notifications_while_away: false,
            disable_online_indication: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonalRecord {
    pub profile: ProfileRecord,
    pub display_name: Option<String>,
    pub notification: NotificationRecord,
    pub channels: NotificationChannels,
    pub time_zone: String,
    pub week_start: String,
    pub date_format: String,
    pub time_format: String,
    pub time_off: Vec<TimeOff>,
    pub working_status: WorkingStatus,
    pub today: String,
    pub time_zones: Vec<TimeZone>,
}

/// A person's display projection for a profile card. Authorization and wire
/// ids stay with the caller; an unknown account is simply absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonRecord {
    pub username: String,
    pub title: Option<String>,
    pub avatar_data_url: Option<String>,
}

pub fn person(db: &mut impl GenericClient, account: Uuid) -> Result<Option<PersonRecord>, Error> {
    let row = db
        .query_opt(
            "SELECT a.username,NULLIF(p.title,''),p.avatar_data_url
             FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id
             WHERE a.id=$1",
            &[&account],
        )
        .map_err(unavailable("person profile"))?;
    Ok(row.map(|row| PersonRecord {
        username: row.get(0),
        title: row.get(1),
        avatar_data_url: row.get(2),
    }))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MyWorkPreferencesRecord {
    pub revision: i64,
    pub board_ids: Vec<Uuid>,
    pub person_ids: Vec<String>,
    pub hide_done: bool,
}

impl Default for MyWorkPreferencesRecord {
    fn default() -> Self {
        Self {
            revision: 0,
            board_ids: Vec::new(),
            person_ids: Vec::new(),
            hide_done: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MyWorkPreferencesEdit {
    pub expected_revision: i64,
    pub board_ids: Vec<Uuid>,
    pub person_ids: Vec<String>,
    pub hide_done: bool,
}

fn my_work_preferences_row(row: &postgres::Row) -> MyWorkPreferencesRecord {
    MyWorkPreferencesRecord {
        revision: row.get(0),
        board_ids: row.get(1),
        person_ids: row.get(2),
        hide_done: row.get(3),
    }
}

/// Read the stored My Work preferences; an absent profile row is the
/// revision-zero default with no selections.
pub fn my_work_preferences(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<MyWorkPreferencesRecord, Error> {
    let row = db
        .query_opt(
            "SELECT revision,my_work_board_ids,my_work_person_ids,my_work_hide_done
             FROM personal_profiles WHERE account_id=$1",
            &[&account],
        )
        .map_err(unavailable("my work preferences"))?;
    Ok(row
        .as_ref()
        .map_or_else(MyWorkPreferencesRecord::default, my_work_preferences_row))
}

/// Materialise the default profile row and hold it through the caller's
/// transaction while the server validates the selections.
pub fn lock_my_work_preferences(
    tx: &mut Transaction<'_>,
    account: Uuid,
) -> Result<MyWorkPreferencesRecord, Error> {
    tx.execute(
        "INSERT INTO personal_profiles(account_id) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&account],
    )
    .map_err(unavailable("my work preferences"))?;
    let row = tx
        .query_one(
            "SELECT revision,my_work_board_ids,my_work_person_ids,my_work_hide_done
             FROM personal_profiles WHERE account_id=$1 FOR UPDATE",
            &[&account],
        )
        .map_err(unavailable("my work preferences"))?;
    Ok(my_work_preferences_row(&row))
}

/// Compare-and-set the locked preferences and return the accepted record.
pub fn save_my_work_preferences(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: MyWorkPreferencesEdit,
) -> Result<MyWorkPreferencesRecord, Error> {
    let changed = tx
        .execute(
            "UPDATE personal_profiles SET my_work_board_ids=$2,my_work_person_ids=$3,
                 my_work_hide_done=$4,revision=revision+1,updated_at=now()
             WHERE account_id=$1 AND revision=$5",
            &[
                &account,
                &edit.board_ids,
                &edit.person_ids,
                &edit.hide_done,
                &edit.expected_revision,
            ],
        )
        .map_err(unavailable("my work preferences"))?;
    if changed != 1 {
        return Err(Error::Conflict);
    }
    my_work_preferences(tx, account)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileEdit {
    pub expected_revision: i64,
    pub name: String,
    pub email: Option<String>,
    pub title: Option<String>,
    pub phone: Option<String>,
    pub mobile_phone: Option<String>,
    pub location: Option<String>,
    pub birthday: Option<String>,
    pub work_anniversary: Option<String>,
    pub avatar_data_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionalEdit {
    pub expected_revision: i64,
    pub time_zone: String,
    pub date_format: String,
    pub time_format: String,
    pub week_start: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkingStatusEdit {
    pub expected_revision: i64,
    pub working_status: WorkingStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddTimeOffEdit {
    pub expected_revision: i64,
    pub id: Uuid,
    pub start_date: String,
    pub end_date: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveTimeOffEdit {
    pub expected_revision: i64,
    pub id: Uuid,
}

struct Revisions {
    profile: i64,
    notification: i64,
}

impl Revisions {
    fn total(&self) -> i64 {
        self.profile + self.notification
    }
}

fn valid_date(s: &str) -> bool {
    if s.len() != 10
        || !s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 4 | 7) {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let Ok(year) = s[..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = s[5..7].parse::<usize>() else {
        return false;
    };
    let Ok(day) = s[8..].parse::<u32>() else {
        return false;
    };
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    day <= days[month - 1]
}

/// Inclusive weekdays in a bounded civil-date range. The query is date
/// arithmetic and validation; no account record is read or written.
pub fn weekdays(db: &mut impl GenericClient, a: &str, b: &str) -> Result<i32, Error> {
    if !valid_date(a) || !valid_date(b) || a > b || a < "1900-01-01" || b > "2100-12-31" {
        return Err(Error::Invalid);
    }
    let row = db
        .query_one(
            "SELECT $2::text::date-$1::text::date,count(*)::int
             FROM generate_series(0,least(365,$2::text::date-$1::text::date)) AS d
             WHERE extract(isodow from $1::text::date+d)<=5",
            &[&a, &b],
        )
        .map_err(|_| Error::Invalid)?;
    if row.get::<_, i32>(0) >= 366 {
        return Err(Error::Invalid);
    }
    Ok(row.get(1))
}

/// Materialise the revision-zero default rows and hold them for the rest of the
/// caller's transaction.
fn lock_revisions(tx: &mut Transaction<'_>, account: Uuid) -> Result<Revisions, Error> {
    tx.execute(
        "INSERT INTO personal_profiles (account_id) VALUES ($1)
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable("personal settings"))?;
    tx.execute(
        "INSERT INTO account_notification_preferences (account_id, email)
         SELECT $1, email FROM accounts WHERE id = $1
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable("personal settings"))?;
    let row = tx
        .query_opt(
            "SELECT p.revision, n.revision
             FROM personal_profiles p
             JOIN account_notification_preferences n ON n.account_id = p.account_id
             WHERE p.account_id=$1 FOR UPDATE OF p, n",
            &[&account],
        )
        .map_err(unavailable("personal settings"))?
        .ok_or(Error::NotFound)?;
    Ok(Revisions {
        profile: row.get(0),
        notification: row.get(1),
    })
}

fn check_revision(tx: &mut Transaction<'_>, account: Uuid, expected: i64) -> Result<(), Error> {
    let revisions = lock_revisions(tx, account)?;
    if revisions.total() != expected {
        return Err(Error::Conflict);
    }
    Ok(())
}

/// Verify an accepted combined revision and lock both rows for the caller.
pub fn require_revision(
    tx: &mut Transaction<'_>,
    account: Uuid,
    expected: i64,
) -> Result<(), Error> {
    check_revision(tx, account, expected)
}

fn read_time_off(db: &mut impl GenericClient, account: Uuid) -> Result<Vec<TimeOff>, Error> {
    let rows = db
        .query(
            "SELECT (e->>'id')::uuid, e->>'start_date', e->>'end_date',
                    (e->>'days')::int, (e->>'removed')::boolean
             FROM personal_profiles p,
                  jsonb_array_elements(p.time_off) WITH ORDINALITY AS t(e, ord)
             WHERE p.account_id=$1 ORDER BY t.ord",
            &[&account],
        )
        .map_err(unavailable("personal profile"))?;
    Ok(rows
        .into_iter()
        .map(|row| TimeOff {
            id: row.get(0),
            start_date: row.get(1),
            end_date: row.get(2),
            days: row.get(3),
            removed: row.get(4),
        })
        .collect())
}

/// Read the complete personal-settings record. Profile and notification rows
/// are expected to exist; `lock` materialises them first.
pub fn load(db: &mut impl GenericClient, account: Uuid) -> Result<PersonalRecord, Error> {
    let profile = settings::profile(db, account)?;
    let notification = settings::notification_settings(db, account)?;
    let channels = settings::notification_channels(db, account)?;
    let row = db
        .query_opt(
            "SELECT p.display_name, p.time_zone, p.week_start, p.date_format,
                    p.time_format, p.working_status::text,
                    p.working_status->>'kind',
                    p.working_status->>'start_date',
                    p.working_status->>'end_date',
                    coalesce((p.working_status->>'disable_notifications_while_away')::boolean, false),
                    coalesce((p.working_status->>'disable_online_indication')::boolean, false),
                    (now() AT TIME ZONE p.time_zone)::date::text
             FROM personal_profiles p
             JOIN account_notification_preferences n ON n.account_id = p.account_id
             WHERE p.account_id=$1",
            &[&account],
        )
        .map_err(unavailable("personal profile"))?
        .ok_or(Error::NotFound)?;
    let working_raw: String = row.get(5);
    let working_status = if working_raw == "{}" {
        WorkingStatus::default()
    } else {
        let kind: Option<String> = row.get(6);
        let Some(kind) = kind else {
            return Err(Error::Invalid);
        };
        WorkingStatus {
            kind,
            start_date: row.get(7),
            end_date: row.get(8),
            disable_notifications_while_away: row.get(9),
            disable_online_indication: row.get(10),
        }
    };
    let time_off = read_time_off(db, account)?;
    let time_zones = db
        .query(
            "SELECT DISTINCT name, (extract(epoch FROM utc_offset)/60)::int
             FROM pg_timezone_names WHERE (name LIKE '%/%' OR name='UTC')
             AND name NOT LIKE 'posix/%' AND name NOT LIKE 'right/%' ORDER BY name",
            &[],
        )
        .map_err(unavailable("personal profile"))?
        .into_iter()
        .map(|row| TimeZone {
            name: row.get(0),
            offset_minutes: row.get(1),
        })
        .collect();
    Ok(PersonalRecord {
        profile,
        display_name: row.get(0),
        notification,
        channels,
        time_zone: row.get(1),
        week_start: row.get(2),
        date_format: row.get(3),
        time_format: row.get(4),
        time_off,
        working_status,
        today: row.get(11),
        time_zones,
    })
}

/// Materialise both default rows, lock them, and return the current record.
pub fn lock(tx: &mut Transaction<'_>, account: Uuid) -> Result<PersonalRecord, Error> {
    lock_revisions(tx, account)?;
    load(tx, account)
}

fn optional(value: Option<String>, limit: usize) -> Result<Option<String>, Error> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.chars().any(char::is_control) || trimmed.encode_utf16().count() > limit {
        return Err(Error::Invalid);
    }
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn save_time_off(
    tx: &mut Transaction<'_>,
    account: Uuid,
    entries: &[TimeOff],
) -> Result<(), Error> {
    let ids: Vec<Uuid> = entries.iter().map(|entry| entry.id).collect();
    let starts: Vec<String> = entries
        .iter()
        .map(|entry| entry.start_date.clone())
        .collect();
    let ends: Vec<String> = entries.iter().map(|entry| entry.end_date.clone()).collect();
    let days: Vec<i32> = entries.iter().map(|entry| entry.days).collect();
    let removed: Vec<bool> = entries.iter().map(|entry| entry.removed).collect();
    tx.execute(
        "UPDATE personal_profiles SET time_off = (
             SELECT coalesce(jsonb_agg(jsonb_build_object(
                 'id', t.id::text,
                 'start_date', t.start_date,
                 'end_date', t.end_date,
                 'days', t.days,
                 'removed', t.removed
             ) ORDER BY t.ord), '[]'::jsonb)
             FROM unnest($2::uuid[], $3::text[], $4::text[], $5::int[], $6::boolean[])
                  WITH ORDINALITY AS t(id, start_date, end_date, days, removed, ord)
         ), revision=revision+1, updated_at=now()
         WHERE account_id=$1",
        &[&account, &ids, &starts, &ends, &days, &removed],
    )
    .map_err(unavailable("personal settings"))?;
    Ok(())
}

pub fn save_profile(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: ProfileEdit,
) -> Result<(), Error> {
    check_revision(tx, account, edit.expected_revision)?;
    let name = edit.name.trim();
    if name.is_empty() || name.chars().any(char::is_control) || name.encode_utf16().count() > 160 {
        return Err(Error::Invalid);
    }
    let email = settings::email(edit.email)?;
    let title = optional(edit.title, 160)?;
    let phone = optional(edit.phone, 80)?;
    let mobile_phone = optional(edit.mobile_phone, 80)?;
    let location = optional(edit.location, 500)?;
    let avatar = optional(edit.avatar_data_url, 175_000)?;
    if [&edit.birthday, &edit.work_anniversary]
        .into_iter()
        .flatten()
        .any(|value| !valid_date(value))
    {
        return Err(Error::Invalid);
    }
    tx.execute(
        "UPDATE personal_profiles SET display_name=$2,title=$3,phone=$4,mobile_phone=$5,
             location=$6,birthday=$7::text::date,work_anniversary=$8::text::date,
             avatar_data_url=$9,revision=revision+1,updated_at=now() WHERE account_id=$1",
        &[
            &account,
            &name,
            &title,
            &phone,
            &mobile_phone,
            &location,
            &edit.birthday,
            &edit.work_anniversary,
            &avatar,
        ],
    )
    .map_err(|_| Error::Invalid)?;
    tx.execute(
        "UPDATE account_notification_preferences SET email=$2,updated_at=now() WHERE account_id=$1",
        &[&account, &email],
    )
    .map_err(unavailable("personal settings"))?;
    Ok(())
}

pub fn save_regional(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: RegionalEdit,
) -> Result<(), Error> {
    check_revision(tx, account, edit.expected_revision)?;
    let zone = edit.time_zone.trim();
    if !matches!(edit.date_format.as_str(), "DAY_FIRST" | "MONTH_FIRST")
        || !matches!(
            edit.time_format.as_str(),
            "TWELVE_HOUR" | "TWENTY_FOUR_HOUR"
        )
        || !matches!(edit.week_start.as_str(), "monday" | "sunday")
    {
        return Err(Error::Invalid);
    }
    let valid_zone: bool = tx
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM pg_timezone_names WHERE name=$1
             AND (name LIKE '%/%' OR name='UTC')
             AND name NOT LIKE 'posix/%' AND name NOT LIKE 'right/%')",
            &[&zone],
        )
        .map_err(unavailable("personal settings"))?
        .get(0);
    if !valid_zone {
        return Err(Error::Invalid);
    }
    tx.execute(
        "UPDATE personal_profiles SET time_zone=$2,date_format=$3,time_format=$4,
             week_start=$5,revision=revision+1,updated_at=now() WHERE account_id=$1",
        &[
            &account,
            &zone,
            &edit.date_format,
            &edit.time_format,
            &edit.week_start,
        ],
    )
    .map_err(unavailable("personal settings"))?;
    tx.execute(
        "INSERT INTO personal_users(id, revision, date_format, time_format)
         VALUES ($1, 1, lower($2), lower($3))
         ON CONFLICT (id) DO UPDATE SET revision=personal_users.revision+1,
         date_format=excluded.date_format, time_format=excluded.time_format",
        &[&account, &edit.date_format, &edit.time_format],
    )
    .map_err(unavailable("personal settings"))?;
    Ok(())
}

const WORKING_KINDS: [&str; 8] = [
    "IN_OFFICE",
    "WORKING_FROM_HOME",
    "OUT_SICK",
    "ON_BREAK",
    "OUT_OF_OFFICE",
    "WORKING_OUTSIDE",
    "FAMILY_TIME",
    "DO_NOT_DISTURB",
];

pub fn save_working_status(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: WorkingStatusEdit,
) -> Result<(), Error> {
    check_revision(tx, account, edit.expected_revision)?;
    let mut status = edit.working_status;
    if !WORKING_KINDS.contains(&status.kind.as_str()) || status.disable_online_indication {
        return Err(Error::Invalid);
    }
    match (&status.start_date, &status.end_date) {
        (Some(a), Some(b)) => {
            weekdays(tx, a, b)?;
        }
        (None, None) => {}
        _ => return Err(Error::Invalid),
    }
    if status.kind == "IN_OFFICE" {
        status.start_date = None;
        status.end_date = None;
        status.disable_notifications_while_away = false;
    }
    tx.execute(
        "UPDATE personal_profiles SET working_status=jsonb_build_object(
             'kind',$2::text,'start_date',$3::text,'end_date',$4::text,
             'disable_notifications_while_away',$5::boolean,
             'disable_online_indication',$6::boolean),
             revision=revision+1, updated_at=now() WHERE account_id=$1",
        &[
            &account,
            &status.kind,
            &status.start_date,
            &status.end_date,
            &status.disable_notifications_while_away,
            &status.disable_online_indication,
        ],
    )
    .map_err(unavailable("personal settings"))?;
    Ok(())
}

pub fn add_time_off(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: AddTimeOffEdit,
) -> Result<(), Error> {
    let revisions = lock_revisions(tx, account)?;
    let mut entries = read_time_off(tx, account)?;
    if let Some(existing) = entries.iter().find(|entry| entry.id == edit.id) {
        if existing.start_date != edit.start_date || existing.end_date != edit.end_date {
            return Err(Error::TimeOffConflict);
        }
        return Ok(());
    }
    if revisions.total() != edit.expected_revision {
        return Err(Error::Conflict);
    }
    if edit.id.is_nil() || entries.len() >= 1000 {
        return Err(Error::Invalid);
    }
    let days = weekdays(tx, &edit.start_date, &edit.end_date)?;
    entries.push(TimeOff {
        id: edit.id,
        start_date: edit.start_date,
        end_date: edit.end_date,
        days,
        removed: false,
    });
    save_time_off(tx, account, &entries)
}

pub fn remove_time_off(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: RemoveTimeOffEdit,
) -> Result<(), Error> {
    let revisions = lock_revisions(tx, account)?;
    let mut entries = read_time_off(tx, account)?;
    if entries
        .iter()
        .any(|entry| entry.id == edit.id && entry.removed)
    {
        return Ok(());
    }
    if revisions.total() != edit.expected_revision {
        return Err(Error::Conflict);
    }
    let entry = entries
        .iter_mut()
        .find(|entry| entry.id == edit.id)
        .ok_or(Error::NotFound)?;
    entry.removed = true;
    save_time_off(tx, account, &entries)
}
