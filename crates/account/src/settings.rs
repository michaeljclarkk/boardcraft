//! The reader's own profile projection and notification preferences.
//!
//! The server keeps the wire shapes and HTTP/GraphQL status mapping; these
//! operations own the persistent reads, revision checks and accepted values.
use crate::Role;
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The submitted value is outside what the account records accept.
    Invalid,
    /// The submitted revision does not name the current record.
    Conflict,
    /// The account record does not exist.
    NotFound,
    /// The database could not complete the operation.
    Unavailable,
}

fn unavailable<E>(operation: &'static str) -> impl FnOnce(E) -> Error {
    move |_| {
        log::error!("account {operation} unavailable");
        Error::Unavailable
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRecord {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    pub role: Role,
    pub title: Option<String>,
    pub phone: Option<String>,
    pub mobile_phone: Option<String>,
    pub location: Option<String>,
    pub birthday: Option<String>,
    pub work_anniversary: Option<String>,
    pub avatar_data_url: Option<String>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationPreferences {
    pub push_enabled: bool,
    pub email_enabled: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            push_enabled: true,
            email_enabled: false,
            mentions: true,
            assignments: true,
            replies: true,
            reactions: true,
            automations: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationRecord {
    pub revision: i64,
    pub email: Option<String>,
    pub preferences: NotificationPreferences,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationEdit {
    pub expected_revision: i64,
    pub email: Option<String>,
    pub preferences: NotificationPreferences,
}

/// The notification switches this account has stored. Absent switches keep the
/// defaults the reader last saw, including the switches that are not offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationChannels {
    pub mention_in_app: bool,
    pub mention_email: bool,
    pub assignment_in_app: bool,
    pub assignment_email: bool,
    pub reply_in_app: bool,
    pub reply_email: bool,
    pub reaction_in_app: bool,
    pub reaction_email: bool,
    pub automation_in_app: bool,
    pub automation_email: bool,
    pub owned_item_update_in_app: bool,
    pub owned_item_update_email: bool,
}

impl Default for NotificationChannels {
    fn default() -> Self {
        Self {
            mention_in_app: true,
            mention_email: true,
            assignment_in_app: true,
            assignment_email: true,
            reply_in_app: true,
            reply_email: true,
            reaction_in_app: true,
            reaction_email: false,
            automation_in_app: true,
            automation_email: true,
            owned_item_update_in_app: false,
            owned_item_update_email: false,
        }
    }
}

pub fn profile(db: &mut impl GenericClient, account: Uuid) -> Result<ProfileRecord, Error> {
    let row = db
        .query_opt(
            "SELECT a.username, a.email, a.role,
                    p.title, p.phone, p.mobile_phone, p.location,
                    p.birthday::text, p.work_anniversary::text, p.avatar_data_url,
                    COALESCE(p.revision, 0)
             FROM accounts a
             LEFT JOIN personal_profiles p ON p.account_id = a.id
             WHERE a.id = $1",
            &[&account],
        )
        .map_err(unavailable("personal profile"))?
        .ok_or(Error::NotFound)?;
    let role = Role::from_database(row.get::<_, &str>(2))
        .ok_or_else(|| unavailable("personal profile")(()))?;
    Ok(ProfileRecord {
        id: account,
        name: row.get(0),
        email: row.get(1),
        role,
        title: row.get(3),
        phone: row.get(4),
        mobile_phone: row.get(5),
        location: row.get(6),
        birthday: row.get(7),
        work_anniversary: row.get(8),
        avatar_data_url: row.get(9),
        revision: row.get(10),
    })
}

fn normalized_title(title: Option<String>) -> Result<Option<String>, Error> {
    let Some(value) = title else {
        return Ok(None);
    };
    let title = value.trim();
    if title.encode_utf16().count() > 160 || value.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    Ok((!title.is_empty()).then(|| title.to_owned()))
}

/// Compare-and-set only the title. An absent profile row is the revision-zero
/// default, so both absent and existing rows pass through the same check.
pub fn save_profile_title(
    tx: &mut Transaction<'_>,
    account: Uuid,
    expected_revision: i64,
    title: Option<String>,
) -> Result<ProfileRecord, Error> {
    if !(0..i32::MAX as i64).contains(&expected_revision) {
        return Err(Error::Invalid);
    }
    let title = normalized_title(title)?;
    tx.execute(
        "INSERT INTO personal_profiles (account_id) VALUES ($1)
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable("personal profile"))?;
    let changed = tx
        .execute(
            "UPDATE personal_profiles SET title=$3, revision=revision+1, updated_at=now()
             WHERE account_id=$1 AND revision=$2",
            &[&account, &expected_revision, &title],
        )
        .map_err(unavailable("personal profile"))?;
    if changed == 0 {
        return Err(Error::Conflict);
    }
    profile(tx, account)
}

/// The first read materialises the account's defaults, including the account
/// address as the initial notification email. The revision starts at zero.
pub fn notification_settings(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<NotificationRecord, Error> {
    materialize_notifications(db, account)?;
    read_notification(db, account)
}

fn materialize_notifications(db: &mut impl GenericClient, account: Uuid) -> Result<(), Error> {
    db.execute(
        "INSERT INTO account_notification_preferences (account_id, email)
         SELECT $1, email FROM accounts WHERE id = $1
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable("notification settings"))?;
    Ok(())
}

fn read_notification(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<NotificationRecord, Error> {
    let row = db
        .query_opt(
            "SELECT revision, email, push_enabled, email_enabled, mentions,
                    assignments, replies, reactions, automations
             FROM account_notification_preferences WHERE account_id=$1",
            &[&account],
        )
        .map_err(unavailable("notification settings"))?
        .ok_or(Error::NotFound)?;
    Ok(NotificationRecord {
        revision: row.get(0),
        email: row.get(1),
        preferences: NotificationPreferences {
            push_enabled: row.get(2),
            email_enabled: row.get(3),
            mentions: row.get(4),
            assignments: row.get(5),
            replies: row.get(6),
            reactions: row.get(7),
            automations: row.get(8),
        },
    })
}

pub fn save_notification_settings(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: NotificationEdit,
) -> Result<NotificationRecord, Error> {
    let email = email(edit.email)?;
    if edit.expected_revision < 0 {
        return Err(Error::Invalid);
    }
    materialize_notifications(tx, account)?;
    let p = &edit.preferences;
    let changed = tx
        .execute(
            "UPDATE account_notification_preferences
             SET email=$3, push_enabled=$4, email_enabled=$5, mentions=$6,
                 assignments=$7, replies=$8, reactions=$9, automations=$10,
                 revision=revision+1, updated_at=now()
             WHERE account_id=$1 AND revision=$2",
            &[
                &account,
                &edit.expected_revision,
                &email,
                &p.push_enabled,
                &p.email_enabled,
                &p.mentions,
                &p.assignments,
                &p.replies,
                &p.reactions,
                &p.automations,
            ],
        )
        .map_err(unavailable("notification settings"))?;
    if changed == 0 {
        return Err(Error::Conflict);
    }
    read_notification(tx, account)
}

/// Trim and validate the notification address. Empty is "not set"; a value has
/// to be one bare address, not a display name or a list.
pub fn email(value: Option<String>) -> Result<Option<String>, Error> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > 254
        || trimmed.chars().any(|c| {
            c.is_whitespace() || matches!(c, '<' | '>' | ',' | ';' | '"' | '(' | ')' | '\\')
        })
    {
        return Err(Error::Invalid);
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(Error::Invalid);
    };
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || local.starts_with('.')
        || local.ends_with('.')
    {
        return Err(Error::Invalid);
    }
    Ok(Some(trimmed.to_owned()))
}

pub fn notification_channels(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<NotificationChannels, Error> {
    let row = db
        .query_opt(
            "SELECT coalesce((channels->>'mention_email')::boolean, true),
                    coalesce((channels->>'assignment_in_app')::boolean, true),
                    coalesce((channels->>'assignment_email')::boolean, true),
                    coalesce((channels->>'reply_in_app')::boolean, true),
                    coalesce((channels->>'reply_email')::boolean, true),
                    coalesce((channels->>'reaction_in_app')::boolean, true),
                    coalesce((channels->>'automation_in_app')::boolean, true),
                    coalesce((channels->>'automation_email')::boolean, true),
                    coalesce((channels->>'owned_item_update_in_app')::boolean, false),
                    coalesce((channels->>'owned_item_update_email')::boolean, false)
             FROM account_notification_preferences WHERE account_id=$1",
            &[&account],
        )
        .map_err(unavailable("notification channels"))?
        .ok_or(Error::NotFound)?;
    Ok(NotificationChannels {
        mention_in_app: true,
        mention_email: row.get(0),
        assignment_in_app: row.get(1),
        assignment_email: row.get(2),
        reply_in_app: row.get(3),
        reply_email: row.get(4),
        reaction_in_app: row.get(5),
        reaction_email: false,
        automation_in_app: row.get(6),
        automation_email: row.get(7),
        owned_item_update_in_app: row.get(8),
        owned_item_update_email: row.get(9),
    })
}

pub fn save_notification_channels(
    db: &mut impl GenericClient,
    account: Uuid,
    channels: &NotificationChannels,
) -> Result<(), Error> {
    if !channels.mention_in_app || channels.reaction_email {
        return Err(Error::Invalid);
    }
    let changed = db
        .execute(
            "UPDATE account_notification_preferences
             SET channels = jsonb_build_object(
                 'mention_in_app',$2::boolean,'mention_email',$3::boolean,
                 'assignment_in_app',$4::boolean,'assignment_email',$5::boolean,
                 'reply_in_app',$6::boolean,'reply_email',$7::boolean,
                 'reaction_in_app',$8::boolean,'reaction_email',$9::boolean,
                 'automation_in_app',$10::boolean,'automation_email',$11::boolean,
                 'owned_item_update_in_app',$12::boolean,'owned_item_update_email',$13::boolean)
             WHERE account_id=$1",
            &[
                &account,
                &channels.mention_in_app,
                &channels.mention_email,
                &channels.assignment_in_app,
                &channels.assignment_email,
                &channels.reply_in_app,
                &channels.reply_email,
                &channels.reaction_in_app,
                &channels.reaction_email,
                &channels.automation_in_app,
                &channels.automation_email,
                &channels.owned_item_update_in_app,
                &channels.owned_item_update_email,
            ],
        )
        .map_err(unavailable("notification channels"))?;
    if changed == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// The workspace's account-wide default inbox switches and landing page.
/// `my_work` is the stored landing-page choice; the server maps it to its wire
/// enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountDefaultsRecord {
    pub revision: i32,
    pub my_work: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
    pub push_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountDefaultsEdit {
    pub expected_revision: i32,
    pub my_work: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
    pub push_enabled: bool,
}

fn read_account_defaults(db: &mut impl GenericClient) -> Result<AccountDefaultsRecord, Error> {
    let row = db
        .query_opt(
            "SELECT revision,my_work,mentions,assignments,replies,reactions,
                    automations,push_enabled FROM account_defaults",
            &[],
        )
        .map_err(unavailable("account defaults"))?
        .ok_or(Error::NotFound)?;
    Ok(AccountDefaultsRecord {
        revision: row.get(0),
        my_work: row.get(1),
        mentions: row.get(2),
        assignments: row.get(3),
        replies: row.get(4),
        reactions: row.get(5),
        automations: row.get(6),
        push_enabled: row.get(7),
    })
}

pub fn account_defaults(db: &mut impl GenericClient) -> Result<AccountDefaultsRecord, Error> {
    read_account_defaults(db)
}

/// Compare-and-set the singleton defaults. The revision advances only when one
/// of the stored switches or the landing page actually changes.
pub fn save_account_defaults(
    tx: &mut Transaction<'_>,
    edit: AccountDefaultsEdit,
) -> Result<AccountDefaultsRecord, Error> {
    let changed = tx
        .execute(
            "UPDATE account_defaults SET
              revision=revision+((my_work,mentions,assignments,replies,reactions,automations,push_enabled)
              IS DISTINCT FROM ($2,$3,$4,$5,$6,$7,$8))::int,
              my_work=$2,mentions=$3,assignments=$4,replies=$5,reactions=$6,automations=$7,push_enabled=$8
              WHERE revision=$1",
            &[
                &edit.expected_revision,
                &edit.my_work,
                &edit.mentions,
                &edit.assignments,
                &edit.replies,
                &edit.reactions,
                &edit.automations,
                &edit.push_enabled,
            ],
        )
        .map_err(unavailable("account defaults"))?;
    if changed != 1 {
        return Err(Error::Conflict);
    }
    read_account_defaults(tx)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountNameRecord {
    pub display_name: String,
    pub revision: i32,
}

fn read_account_name(db: &mut impl GenericClient) -> Result<AccountNameRecord, Error> {
    let row = db
        .query_opt(
            "SELECT display_name,name_revision FROM account_defaults",
            &[],
        )
        .map_err(unavailable("account name"))?
        .ok_or(Error::NotFound)?;
    Ok(AccountNameRecord {
        display_name: row.get(0),
        revision: row.get(1),
    })
}

pub fn account_name(db: &mut impl GenericClient) -> Result<AccountNameRecord, Error> {
    read_account_name(db)
}

/// Compare-and-set the workspace's display name. Saving the same accepted name
/// again succeeds without advancing `name_revision`.
pub fn save_account_name(
    tx: &mut Transaction<'_>,
    expected_revision: i32,
    name: &str,
) -> Result<AccountNameRecord, Error> {
    let name = name.trim();
    if name.is_empty() || name.encode_utf16().count() > 100 || name.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let changed = tx
        .execute(
            "UPDATE account_defaults SET display_name=$2,
                    name_revision=name_revision+(display_name<>$2)::int
             WHERE name_revision=$1",
            &[&expected_revision, &name],
        )
        .map_err(unavailable("account name"))?;
    if changed != 1 {
        return Err(Error::Conflict);
    }
    read_account_name(tx)
}
