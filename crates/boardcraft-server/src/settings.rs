//! App Settings' server destinations: the reader's profile and their
//! notification preferences.
//!
//! Profile and notification saves compare against the accepted revision. The
//! persistent reads and compare-and-set live in `boardcraft-account`; this
//! module keeps the wire mapping, validation and HTTP status mapping.
use boardcraft_account::settings as account_settings;
use boardcraft_api::{
    NotificationSettings, PersonalProfile, SaveProfileTitle, profile_title_value,
};
use postgres::Transaction;
use uuid::Uuid;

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

fn status(error: account_settings::Error) -> u16 {
    match error {
        account_settings::Error::Invalid => 422,
        account_settings::Error::Conflict => 409,
        account_settings::Error::NotFound => 404,
        account_settings::Error::Unavailable => 503,
    }
}

fn wire_profile(record: account_settings::ProfileRecord) -> PersonalProfile {
    PersonalProfile {
        id: record.id.to_string(),
        name: record.name,
        email: Some(record.email),
        role: record.role.as_str().to_owned(),
        title: record.title,
        phone: record.phone,
        mobile_phone: record.mobile_phone,
        location: record.location,
        birthday: record.birthday,
        work_anniversary: record.work_anniversary,
        avatar_data_url: record.avatar_data_url,
        revision: record.revision,
    }
}

fn wire_notifications(record: account_settings::NotificationRecord) -> NotificationSettings {
    NotificationSettings {
        revision: record.revision,
        email: record.email,
        push_enabled: record.preferences.push_enabled,
        email_enabled: record.preferences.email_enabled,
        mentions: record.preferences.mentions,
        assignments: record.preferences.assignments,
        replies: record.preferences.replies,
        reactions: record.preferences.reactions,
        automations: record.preferences.automations,
        delivery_status: crate::notification_delivery::Relay::status(),
    }
}

pub(crate) fn profile(tx: &mut Transaction<'_>, account: Uuid) -> Result<PersonalProfile, u16> {
    account_settings::profile(tx, account)
        .map(wire_profile)
        .map_err(status)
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
    account_settings::save_profile_title(tx, account, input.expected_revision, title)
        .map(wire_profile)
        .map_err(status)
}

pub(crate) fn notification_settings(
    tx: &mut Transaction<'_>,
    account: Uuid,
) -> Result<NotificationSettings, u16> {
    account_settings::notification_settings(tx, account)
        .map(wire_notifications)
        .map_err(status)
}

pub(crate) fn save_notification_settings(
    tx: &mut Transaction<'_>,
    account: Uuid,
    draft: NotificationSettingsDraft,
) -> Result<NotificationSettings, u16> {
    let email = email(draft.email)?;
    account_settings::save_notification_settings(
        tx,
        account,
        account_settings::NotificationEdit {
            expected_revision: draft.expected_revision,
            email,
            preferences: account_settings::NotificationPreferences {
                push_enabled: draft.push_enabled,
                email_enabled: draft.email_enabled,
                mentions: draft.mentions,
                assignments: draft.assignments,
                replies: draft.replies,
                reactions: draft.reactions,
                automations: draft.automations,
            },
        },
    )
    .map(wire_notifications)
    .map_err(status)
}

/// Trim and validate the notification address. Empty is "not set"; a value has
/// to be one bare address, not a display name or a list.
pub(super) fn email(value: Option<String>) -> Result<Option<String>, u16> {
    account_settings::email(value).map_err(|_| 422)
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardcraft_api::SaveNotificationSettings;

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
