//! App Settings' server destinations: the reader's profile and their
//! notification preferences.
//!
//! Profile and notification saves compare against the accepted revision.
use boardcraft_mobile_edit_client::{
    NotificationSettings, PersonalProfile, SaveProfileTitle, profile_title_value,
};
use postgres::Transaction;
use uuid::Uuid;

/// What the payload tells the reader about delivery. It is a preference, not a
/// channel: no notification producer in this port sends email or push.
const DELIVERY_STATUS: &str = "Email and mobile delivery are not configured in this build. These preferences are saved for your account.";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotificationSettingsDraft {
    expected_revision: i64,
    email: Option<String>,
    push_enabled: bool,
    email_enabled: bool,
    mentions: bool,
    assignments: bool,
    replies: bool,
    reactions: bool,
    automations: bool,
}

pub(crate) fn profile(tx: &mut Transaction<'_>, account: Uuid) -> Result<PersonalProfile, u16> {
    let row = tx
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
        .map_err(unavailable)?
        .ok_or(404u16)?;
    Ok(PersonalProfile {
        id: account.to_string(),
        name: row.get(0),
        email: row.get(1),
        role: row.get::<_, String>(2),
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

pub(crate) fn save_profile_title(
    tx: &mut Transaction<'_>,
    account: Uuid,
    input: SaveProfileTitle,
) -> Result<PersonalProfile, u16> {
    if !(0..i32::MAX as i64).contains(&input.expected_revision) {
        return Err(422);
    }
    let title = profile_title_value(&input.title).map_err(|_| 422u16)?;
    // Materialize the default baseline under the unique account key. Both an
    // absent row and an existing row go through the same revision comparison.
    tx.execute(
        "INSERT INTO personal_profiles (account_id) VALUES ($1)
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable)?;
    let changed = tx
        .execute(
            "UPDATE personal_profiles SET title=$3, revision=revision+1, updated_at=now()
             WHERE account_id=$1 AND revision=$2",
            &[&account, &input.expected_revision, &title],
        )
        .map_err(unavailable)?;
    if changed == 0 {
        return Err(409);
    }
    profile(tx, account)
}

pub(crate) fn notification_settings(
    tx: &mut Transaction<'_>,
    account: Uuid,
) -> Result<NotificationSettings, u16> {
    // The first read materialises the account's defaults, including the
    // account address as the initial notification email. This is the row every
    // later save is compared against, so the revision starts at zero.
    tx.execute(
        "INSERT INTO account_notification_preferences (account_id, email)
         SELECT $1, email FROM accounts WHERE id = $1
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable)?;
    read(tx, account)
}

pub(crate) fn save_notification_settings(
    tx: &mut Transaction<'_>,
    account: Uuid,
    draft: NotificationSettingsDraft,
) -> Result<NotificationSettings, u16> {
    let email = email(draft.email)?;
    // Make sure the baseline row exists even if the save arrives first.
    tx.execute(
        "INSERT INTO account_notification_preferences (account_id, email)
         SELECT $1, email FROM accounts WHERE id = $1
         ON CONFLICT (account_id) DO NOTHING",
        &[&account],
    )
    .map_err(unavailable)?;
    if draft.expected_revision < 0 {
        return Err(422);
    }
    let changed = tx
        .execute(
            "UPDATE account_notification_preferences
             SET email=$3, push_enabled=$4, email_enabled=$5, mentions=$6,
                 assignments=$7, replies=$8, reactions=$9, automations=$10,
                 revision=revision+1, updated_at=now()
             WHERE account_id=$1 AND revision=$2",
            &[
                &account,
                &draft.expected_revision,
                &email,
                &draft.push_enabled,
                &draft.email_enabled,
                &draft.mentions,
                &draft.assignments,
                &draft.replies,
                &draft.reactions,
                &draft.automations,
            ],
        )
        .map_err(unavailable)?;
    if changed == 0 {
        // A save at a stale revision is a conflict: the stored preferences are
        // untouched and the reader keeps the edits that produced the rejection.
        return Err(409);
    }
    read(tx, account)
}

fn read(tx: &mut Transaction<'_>, account: Uuid) -> Result<NotificationSettings, u16> {
    let row = tx
        .query_opt(
            "SELECT revision, email, push_enabled, email_enabled, mentions,
                    assignments, replies, reactions, automations
             FROM account_notification_preferences WHERE account_id=$1",
            &[&account],
        )
        .map_err(unavailable)?
        .ok_or(404u16)?;
    Ok(NotificationSettings {
        revision: row.get(0),
        email: row.get(1),
        push_enabled: row.get(2),
        email_enabled: row.get(3),
        mentions: row.get(4),
        assignments: row.get(5),
        replies: row.get(6),
        reactions: row.get(7),
        automations: row.get(8),
        delivery_status: DELIVERY_STATUS.into(),
    })
}

/// Trim and validate the notification address. Empty is "not set"; a value has
/// to be one bare address, not a display name or a list.
pub(super) fn email(value: Option<String>) -> Result<Option<String>, u16> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.chars().any(char::is_control) {
        return Err(422);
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
        return Err(422);
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(422);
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
        return Err(422);
    }
    Ok(Some(trimmed.to_owned()))
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("personal settings unavailable sqlstate={:?}", error.code());
    503
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardcraft_mobile_edit_client::SaveNotificationSettings;

    #[test]
    fn email_accepts_one_bare_address_and_clears_empty() {
        assert_eq!(
            email(Some(" owner@example.test ".into())),
            Ok(Some("owner@example.test".into()))
        );
        assert_eq!(email(Some("   ".into())), Ok(None));
        assert_eq!(email(None), Ok(None));
    }

    #[test]
    fn email_rejects_display_names_lists_and_incomplete_domains() {
        for invalid in [
            "Owner <owner@example.test>",
            "owner@example.test, other@example.test",
            "owner@localhost",
            "@example.test",
            "owner@",
            "owner example@test.test",
        ] {
            assert_eq!(email(Some(invalid.into())), Err(422), "{invalid}");
        }
    }

    #[test]
    fn draft_rejects_unknown_fields() {
        assert!(
            serde_json::from_value::<NotificationSettingsDraft>(serde_json::json!({
                "expected_revision": 0,
                "email": null,
                "push_enabled": true,
                "email_enabled": false,
                "mentions": true,
                "assignments": true,
                "replies": true,
                "reactions": true,
                "automations": true,
                "unexpected": 1
            }))
            .is_err()
        );
    }

    #[test]
    fn draft_matches_the_client_save_shape() {
        let accepted = NotificationSettings {
            revision: 4,
            email: Some("owner@example.test".into()),
            ..NotificationSettings::default()
        };
        let save = SaveNotificationSettings::from_accepted(&accepted);
        let value = serde_json::to_value(save).unwrap();
        let draft: NotificationSettingsDraft = serde_json::from_value(value).unwrap();
        assert_eq!(draft.expected_revision, 4);
        assert_eq!(draft.email.as_deref(), Some("owner@example.test"));
        assert!(draft.push_enabled);
    }
}
