---
id: realtime
name: Realtime
order: 10
percent: 100
code: crates/mobile-edit-host/src/realtime.rs, crates/mobile-edit-client/src/realtime.rs, crates/boardcraft-ui/src/groups.rs, crates/desktop/src/connected.rs, android/src/realtime.rs, crates/web/src/session.rs
---
# Realtime

Live board refresh and presence: the SignalR equivalent. A second client sees an accepted change without a manual reload.

## Workflows

- [x] Push an accepted board change to another client
- [x] Refresh only the affected rows
- [x] Reconnect and catch up after a disconnect
- [x] Drop updates for a session that lost access

## Notes

2026-12-05 — Realtime 11→100% after the concurrent multi-client acceptance run. Windows, two isolated Chrome sessions and the `Reference_Test_Pixel_16G` Android app all opened Review board `9556925d-ab54-4ad5-b093-a1356a437836`. One Chrome session used a separate Member account (`peer`) while the rest used the owner (`admin`). Renames and Status edits from one client appeared in every other client without `Reload board`; a rename from Chrome appeared on Android, the Member's rename appeared on the owner's Windows/Chrome clients, and a Status edit from Windows appeared on both Chrome sessions and Android. The temporary account and its restore edits were removed afterwards. No screen showed `Saving…`, a save spinner or save-status copy while those writes committed. See the [workflow register](../docs/workflows.md#2026-12-05--concurrent-multi-client-board-realtime).

The host keeps one bounded change history and serves it as a bearer-authorized SSE feed (`GET /navigation/events`). Every frame carries `id: <seq>`. A connecting client may send `Last-Event-ID`, and the host replays every retained event after that sequence; a client that reconnects from seq 6 and asks after 6 received exactly seq 7. `GET /navigation/events/items/{board}/{item}` reads the exact accepted row through normal board authorization; no event carries board data.

Accepted writes publish one post-commit freshness hint. `ItemRenamed` keeps the targeted name path; value edits (cell, Status, connection, time session, extraction) publish `CellChanged` with the item id and update only that item's accepted cells and Status snapshot. Structural changes (create, move, reorder, lifecycle, group/order, column definition, import) publish `BoardChanged` and refresh the board snapshot. A failed or rolled-back write publishes nothing. The GraphQL surface uses the same HTTP operation dispatcher, so a rename is not published twice.

The board does not remount or re-read its structure for a value edit. The row entities, scroll position, folds, selection and open drafts stay exactly where they were; only the changed item's cell values and the matching Status snapshot are merged. A structural write still reconciles the board in place because rows and groups actually moved.

The client exposes a blocking `ChangeFeed::next()` plus `ChangeFeed::subscribe_changes_from(last)`. Windows, Android and the browser reconnect from the last applied sequence instead of stopping or losing the gap. The browser read has a 22-second watchdog (the host sends a padded keep-alive every 10 seconds), so a silently stalled stream becomes a transport failure and the shell reconnects. With Chrome forced offline, a Windows Status edit was missed; when Chrome came back online it reconnected and applied that edit without a reload.

Delivery is filtered by current access, not only access at subscribe. A captured board audience and the live `account_sessions` digests are checked on every board publish; a revoked session's open feed received no events after logout while the authorized clients applied the same change. The UI keeps local drafts: a peer refresh preserves the accepted titles, selection, folds, scroll and every open name/cell draft, applying only newer accepted values.

Not implemented: a presence roster or avatars. The reference has no presence API; “presence” here means concurrent authorized readers, which this feed now supports. Window close still ends the feed worker at its next event rather than immediately; that is not user-visible.
