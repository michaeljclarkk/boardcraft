---
id: notifications
name: Notifications
order: 8
percent: 100
code: crates/board/src/notifications.rs, crates/mobile-edit-host/src/notifications.rs, crates/mobile-edit-client/src/notifications.rs, crates/boardcraft-ui/src/inbox.rs, crates/boardcraft-ui/src/workspace.rs, crates/boardcraft-ui/src/item/updates.rs, crates/mobile-edit-host/src/graphql_notifications.rs, crates/mobile-edit-host/src/notification_delivery.rs, android/src/notification_alert.rs
---
# Notifications

Inbox, preferences, seen state and email/push delivery. A notification points at the record and action that produced it.

## Owner scope, 17 December 2026

Use **Don't Miss** for the conversation workflow, including its GraphQL names. The mobile presentation requires a dedicated conversation with replies. Desktop cards open the corresponding item thread. Include connected background alerts while the app is running. The owner excluded Firebase, delivery after process termination and a live SMTP submission from the completion gate. The owner accepted a live browser bell when the integrated browser cannot grant native alert permission. Horizontal finger panning on Android and automatic restoration from Windows Action Center are required.

## Workflows

- [x] Generate assignments, owned-item updates, mentions, replies, reactions and automation receipts
- [x] Read, mark seen, mark all read and delete
- [x] Configure per-category preferences
- [x] Open the matching item and return to the inbox
- [x] Read a grouped conversation, undo and reply from Don't Miss
- [x] Synchronize unread counts, receipts and channel preferences across clients
- [x] Receive and activate a connected background alert
- [x] Wire authenticated SMTP with STARTTLS and server-managed credentials

## GraphQL contract

The owner chose `dontMiss(offset)`, `dontMissThread(postId, offset)` and `setDontMissRead(postId, ids, undoReadAt)` with `DontMissCard`, `DontMissPage` and `DontMissThread`. Tuesday's documents with those names returned the expected fields on the running host. Groups use the first pending receipt in the past 30 days. A page has up to 20 cards or replies. Each read targets up to 100 captured IDs for one conversation. Undo returns only receipts still carrying the accepted timestamp. Migration 89 adds native reaction IDs and timestamps. Older reactions use the post's last recorded change because the former schema had no reaction time.

## Email administration

Configure the host service with `BOARDCRAFT_RELAY_HOST`, `BOARDCRAFT_RELAY_PORT` (default 587), `BOARDCRAFT_RELAY_CA` (path to a PEM trust bundle), `BOARDCRAFT_RELAY_FROM` and `BOARDCRAFT_RELAY_USERNAME`. Set `BOARDCRAFT_RELAY_PASSWORD_FILE` to a secret file outside the checkout and web root, readable only by the service identity and administrators. A file setting takes precedence over the existing `BOARDCRAFT_RELAY_PASSWORD` environment variable. An unreadable, empty or multiline password file leaves the relay unconfigured. Restart the host after changing its service environment. Users select categories and an email address in personal settings. No client needs the relay credentials.

## Verification

The persistent Review board received a status automation and a real mention from a temporary member. The delivery worker inserted one receipt for each on its first attempt. The automation was archived and the item status restored. No CRM data was edited. Tuesday and Boardcraft each displayed 1,566 CRM items and 42 subitems. The accounts had different receipt histories, and Tuesday had no pending conversations. Its 24 active boards were all Main, so there was no matching private test board for a populated reference comparison.

Windows release and browser displayed the two receipts in the same drawer. Windows read changes reached the idle browser, and Windows preference changes reached the open browser settings. Android opened the exact item and returned to its inbox. Its dedicated Don't Miss screen retained a draft and supported read, Undo and reply. The browser item showed the posted reply. Both native OS notification centers showed the connected alert. Tapping it on Android opened the linked update and marked it read. The browser deep link also marked the receipt read. The integrated browser did not present a permission dialog, and the request timed out to a visible retry. No SMTP credentials were supplied.

On the final guest builds, dragging the phone filters left revealed the full Assigned to me label. Dragging right returned to All without changing the selection. Windows Action Center restored the minimized app, opened the linked update and marked its receipt read. The Windows adapter registers an activation callback for the running app and uses its existing notification response path. All three clients use the shared inbox, interaction state and thread views in `boardcraft-ui`.

Final checks passed 16 GPUI tests, 12 host tests and two PostgreSQL board tests. The loopback STARTTLS test was skipped under the email exemption. Both temporary accounts were disabled, membership and subscriber access removed, test posts and receipts soft-deleted, and the test rule archived. The browser and Windows inboxes were empty and Android showed zero pending conversations.
