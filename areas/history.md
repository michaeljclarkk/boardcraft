---
id: history
name: History and activity
order: 9
percent: 10
code: crates/board/src/history, crates/mobile-edit-host/src/activity.rs, crates/mobile-edit-client/src/activity.rs, crates/boardcraft-ui/src/activity.rs, crates/boardcraft-ui/src/workspace.rs
---
# History and activity

Activity log, updates, revisions and undo. History is append-only and survives restart.

## Workflows

- [x] Record an item rename with actor, time and revision
- [ ] Show board and item activity
- [ ] Undo the last change
- [ ] Keep revisions when a save fails or is retried

## Notes

Windows item activity was observed on Review. On 2026-11-29 the foundation slice added final Status activity in the same transaction as shared item revisions/effects. Windows displayed Empty→Done revision 2; Android displayed Status revisions 4/3/2 from the same cross-client fixture. Board-wide activity, other fields, undo and source-exact colored tiles/relative times remain open; the area estimate stays 10%.
