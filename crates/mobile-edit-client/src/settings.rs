//! The phone's App Settings reads and writes: the resolved theme preference,
//! the reader's profile and their notification preferences.
//!
//! Every shape here is a projection of the server's own records.
use serde::{Deserialize, Serialize};

use crate::{EditError, ThemePalette};

pub const PROFILE_TITLE_LIMIT: usize = 160;

/// Validate a title as entered and turn a blank title into an unset value.
pub fn profile_title_value(value: &str) -> Result<Option<String>, EditError> {
    let title = value.trim();
    if title.encode_utf16().count() > PROFILE_TITLE_LIMIT || value.chars().any(char::is_control) {
        return Err(EditError::InvalidDraft);
    }
    Ok((!title.is_empty()).then(|| title.to_owned()))
}

/// One surface's stored preference and the palette it resolves to.
///
/// `preference` is what the reader chose (`system`, `light`, `dark`, `night`);
/// `palette` is what that choice means on the current platform appearance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeState {
    pub preference: String,
    pub palette: ThemePalette,
}

/// The personal profile the App Settings page displays.
///
/// `email` and `name` come from the account; the remaining fields are optional
/// profile details and read as "Not set" when absent. Dates are civil dates in
/// `YYYY-MM-DD` form, formatted for display by the shared UI.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalProfile {
    pub id: String,
    #[serde(default)]
    pub revision: i64,
    pub name: String,
    pub email: Option<String>,
    pub role: String,
    pub title: Option<String>,
    pub phone: Option<String>,
    pub mobile_phone: Option<String>,
    pub location: Option<String>,
    pub birthday: Option<String>,
    pub work_anniversary: Option<String>,
    pub avatar_data_url: Option<String>,
}

/// A title edit based on the accepted profile revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveProfileTitle {
    pub expected_revision: i64,
    pub title: String,
}

/// The reader's saved notification preferences and their concurrency baseline.
///
/// `revision` is the value a save must name; a save at a stale revision is
/// rejected without changing the stored preferences. `delivery_status` states
/// plainly whether this build can deliver email or push notifications.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationSettings {
    pub revision: i64,
    pub email: Option<String>,
    pub push_enabled: bool,
    pub email_enabled: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
    pub delivery_status: String,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            revision: 0,
            email: None,
            push_enabled: true,
            email_enabled: false,
            mentions: true,
            assignments: true,
            replies: true,
            reactions: true,
            automations: true,
            delivery_status: "Notification delivery is not configured in this build.".into(),
        }
    }
}

/// One revision-checked save of notification preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveNotificationSettings {
    pub expected_revision: i64,
    pub email: Option<String>,
    pub push_enabled: bool,
    pub email_enabled: bool,
    pub mentions: bool,
    pub assignments: bool,
    pub replies: bool,
    pub reactions: bool,
    pub automations: bool,
}

impl SaveNotificationSettings {
    pub fn from_accepted(accepted: &NotificationSettings) -> Self {
        Self {
            expected_revision: accepted.revision,
            email: accepted.email.clone(),
            push_enabled: accepted.push_enabled,
            email_enabled: accepted.email_enabled,
            mentions: accepted.mentions,
            assignments: accepted.assignments,
            replies: accepted.replies,
            reactions: accepted.reactions,
            automations: accepted.automations,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_title_trims_and_counts_utf16_before_saving() {
        assert_eq!(
            profile_title_value("  Product lead  "),
            Ok(Some("Product lead".into()))
        );
        assert_eq!(profile_title_value("   "), Ok(None));
        assert_eq!(
            profile_title_value(" lead\t "),
            Err(EditError::InvalidDraft)
        );
        let maximum = "✨".repeat(PROFILE_TITLE_LIMIT);
        assert_eq!(profile_title_value(&maximum), Ok(Some(maximum)));
        let oversized = "🪴".repeat(PROFILE_TITLE_LIMIT / 2 + 1);
        assert_eq!(
            profile_title_value(&oversized),
            Err(EditError::InvalidDraft)
        );
    }

    #[test]
    fn notification_settings_round_trip_without_unknown_fields() {
        let value = serde_json::json!({
            "revision": 3,
            "email": "owner@example.test",
            "push_enabled": true,
            "email_enabled": false,
            "mentions": true,
            "assignments": true,
            "replies": true,
            "reactions": true,
            "automations": true,
            "delivery_status": "Email delivery is not configured."
        });
        let settings: NotificationSettings = serde_json::from_value(value).unwrap();
        assert_eq!(settings.revision, 3);
        assert_eq!(settings.email.as_deref(), Some("owner@example.test"));
        assert!(settings.push_enabled);
        assert!(!settings.email_enabled);
        assert!(
            serde_json::from_value::<NotificationSettings>(
                serde_json::json!({"revision": 0, "email": null, "push_enabled": true,
                    "email_enabled": false, "mentions": true, "assignments": true,
                    "replies": true, "reactions": true, "automations": true,
                    "delivery_status": "x", "unexpected": true})
            )
            .is_err()
        );
    }

    #[test]
    fn save_input_is_built_from_the_accepted_revision() {
        let accepted = NotificationSettings {
            revision: 7,
            email: Some("a@b.test".into()),
            email_enabled: true,
            ..NotificationSettings::default()
        };
        let save = SaveNotificationSettings::from_accepted(&accepted);
        assert_eq!(save.expected_revision, 7);
        assert_eq!(save.email.as_deref(), Some("a@b.test"));
        assert!(save.email_enabled);
    }

    #[test]
    fn profile_reads_absent_optional_fields() {
        let profile: PersonalProfile = serde_json::from_value(serde_json::json!({
            "id": "0b3d8b5e-8f5f-4b6c-9c0f-2f1b7a6d4c11",
            "name": "Owner",
            "email": null,
            "role": "owner",
            "title": null,
            "phone": null,
            "mobile_phone": null,
            "location": null,
            "birthday": null,
            "work_anniversary": null,
            "avatar_data_url": null
        }))
        .unwrap();
        assert_eq!(profile.name, "Owner");
        assert!(profile.title.is_none());
    }
}
