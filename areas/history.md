---
id: history
name: History and activity
order: 9
percent: 100
code: crates/board/src/history.rs, crates/board/src/history, crates/board/migrations/0090_board_activity.sql, crates/board/migrations/0091_activity_identity.sql, crates/mobile-edit-host/src/graphql_activity.rs, crates/board/src/store/conversations/activity.rs, crates/board/src/automation/engine.rs, crates/mobile-edit-host/src/activity.rs, crates/mobile-edit-client/src/activity.rs, crates/boardcraft-ui/src/activity.rs, crates/boardcraft-ui/src/item/activity.rs, crates/boardcraft-ui/src/item/updates.rs, crates/boardcraft-ui/src/workspace.rs
---
# History and activity

Activity log, updates, revisions and undo. History is append-only and survives restart.

## Owner scope, 17 December 2026

Use Tuesday’s Activity, Last viewed and Updates tabs on desktop, the reference Activity Log sheet on mobile and the shared item log. Updates reuses the item conversation’s Like, Reply, reader list and attachment controls. Exports use the active board filters and the Boardcraft filename.

The owner chose Tuesday’s receipt-based Undo. Ordinary changes remain read-only. The reusable Pal receipt operation links an accepted write to the acting user’s running tool turn. Only an isolated item rename can be undone, after the turn stops, with current write access, a matching item revision and title, and no active board automations. Undo writes a new revision and preserves the original event. The future Pal tool writer must attach its receipt in the same transaction. The owner accepted pgrust verification of receipt creation and Undo. Live Pal tool execution belongs to the future Pal integration.

The shared Rust log uses Boardcraft’s boardLog operation. External clients can also request Tuesday’s typed boardActivity, boardLastViewed, boardActivityUpdates, exportBoardActivity and itemActivity projections. The older revision arrays are available as boardRevisionEntries and itemRevisionEntries.

## Workflows

- [x] Record an item rename with actor, time and revision
- [x] Show board and item activity
- [x] Filter and export the board log, open Last viewed and interact with Updates
- [x] Expose board activity, item activity, viewers, updates and export through typed GraphQL queries
- [x] Undo an eligible Pal rename through its receipt and refuse a stale revision in database tests
- [x] Keep revisions when a save fails or is retried

## Notes

The November estimate predated typed cell history, moves, archive and restore, timers and imported source logs. Migration 90 preserves those records. Migration 91 retains post identifiers on new writes and preserves source events and actors when indexing a retained archive. New activity captures item titles, group names and status colors at write time. Pre-migration records lack those snapshots. Where available the presentation uses the current item name and an unambiguous matching status label color. It does not invent historical metadata or replay imports.

The database supplies the UTC instant for each page. A monotonic timer measures elapsed time after receipt, including for inline update cards. The account time zone controls calendar dates and times. The Windows Docker guest clock was eight hours fast during verification.

The generation audit covered UI, GraphQL, compatibility and MCP item writes, form submissions, import mapping, scheduled and inbound posts, board structure, and automatic field and group changes. The board log records final field effects, while the automation history retains rule executions. Account, team, settings, saved-view, reaction, attachment, notification delivery and background job internals fall outside Tuesday’s activity feed. Board access applies to each page and export. See [the workflow register](../docs/workflows.md) for live observations.
