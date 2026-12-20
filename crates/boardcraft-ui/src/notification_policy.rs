//! Connected push-alert policy shared by the workspace and the native shells.
//!
//! A shell supplies the transport results, its current app visibility and the
//! OS posting; the policy owns which delivered rows may alert. Keeping the
//! decision here means the shared UI and background feed workers agree.

use boardcraft_client::{InboxNotification, NotificationInbox, NotificationSettings};
use uuid::Uuid;

/// Whether the app is being looked at when a delivery arrives. Shells read
/// their lifecycle hook and pass the result here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppVisibility {
    Foreground,
    Background,
}

/// Whether the saved preferences allow push alerts at all.
pub fn push_enabled(settings: &NotificationSettings) -> bool {
    settings.push_enabled
}

/// Whether this row is still an unseen, unread, alert-capable delivery.
pub fn push_eligible(row: &InboxNotification) -> bool {
    row.push_eligible && row.read_at.is_none() && row.seen_at.is_none()
}

/// Whether a delivered row should be posted to the OS now.
pub fn should_alert(
    row: &InboxNotification,
    settings: &NotificationSettings,
    visibility: AppVisibility,
) -> bool {
    push_enabled(settings) && visibility == AppVisibility::Background && push_eligible(row)
}

/// Delivered rows from `inbox`, in inbox order, that should alert now.
pub fn alert_rows<'a>(
    inbox: &'a NotificationInbox,
    delivered: &'a [Uuid],
    settings: &'a NotificationSettings,
    visibility: AppVisibility,
) -> impl Iterator<Item = &'a InboxNotification> + 'a {
    let enabled = push_enabled(settings) && visibility == AppVisibility::Background;
    inbox
        .notifications
        .iter()
        .filter(move |row| enabled && delivered.contains(&row.id) && push_eligible(row))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u128) -> InboxNotification {
        InboxNotification {
            id: Uuid::from_u128(id),
            board_id: Uuid::nil(),
            item_id: Uuid::nil(),
            automation_id: None,
            kind: "automation".into(),
            title: "Review ready".into(),
            message: "Changed".into(),
            sender_name: String::new(),
            push_eligible: true,
            dont_miss_root: None,
            excerpt: None,
            board_name: String::new(),
            item_name: String::new(),
            automation_name: None,
            created_at: "2026-11-28T11:00:00Z".into(),
            created_at_iso: "2026-11-28T11:00:00Z".into(),
            read_at: None,
            seen_at: None,
        }
    }

    fn inbox(notifications: Vec<InboxNotification>) -> NotificationInbox {
        NotificationInbox {
            unread: notifications.len() as i64,
            has_more: false,
            notifications,
        }
    }

    #[test]
    fn alerts_require_push_enabled_background_and_an_unseen_unread_delivery() {
        let settings = NotificationSettings::default();
        let visible = row(1);
        assert!(should_alert(&visible, &settings, AppVisibility::Background));
        assert!(!should_alert(
            &visible,
            &settings,
            AppVisibility::Foreground
        ));

        let mut disabled = settings.clone();
        disabled.push_enabled = false;
        assert!(!should_alert(
            &visible,
            &disabled,
            AppVisibility::Background
        ));

        let mut ineligible = row(1);
        ineligible.push_eligible = false;
        assert!(!should_alert(
            &ineligible,
            &settings,
            AppVisibility::Background
        ));

        let mut read = row(1);
        read.read_at = Some("2026-11-28T11:00:00Z".into());
        assert!(!should_alert(&read, &settings, AppVisibility::Background));

        let mut seen = row(1);
        seen.seen_at = Some("2026-11-28T11:00:00Z".into());
        assert!(!should_alert(&seen, &settings, AppVisibility::Background));
    }

    #[test]
    fn alert_rows_select_only_delivered_eligible_rows_while_backgrounded() {
        let mut read = row(2);
        read.read_at = Some("2026-11-28T11:00:00Z".into());
        let mut seen = row(3);
        seen.seen_at = Some("2026-11-28T11:00:00Z".into());
        let mut ineligible = row(4);
        ineligible.push_eligible = false;
        let delivered = row(1);
        let inbox = inbox(vec![
            delivered.clone(),
            read,
            seen,
            ineligible,
            row(5), // not delivered
        ]);
        let ids = [
            delivered.id,
            Uuid::from_u128(2),
            Uuid::from_u128(3),
            Uuid::from_u128(4),
        ];
        let settings = NotificationSettings::default();

        let alerted = alert_rows(&inbox, &ids, &settings, AppVisibility::Background)
            .map(|row| row.id)
            .collect::<Vec<_>>();
        assert_eq!(alerted, [delivered.id]);
        assert_eq!(
            alert_rows(&inbox, &ids, &settings, AppVisibility::Foreground).count(),
            0
        );
        let mut disabled = settings;
        disabled.push_enabled = false;
        assert_eq!(
            alert_rows(&inbox, &ids, &disabled, AppVisibility::Background).count(),
            0
        );
    }
}
