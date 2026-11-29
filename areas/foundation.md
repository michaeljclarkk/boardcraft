---
id: foundation
name: Foundation: database and store
order: 1
percent: 50
code: crates/board/src/store, crates/board/migrations
---
# Foundation: database and store

Schema, migrations, board/group/item persistence, transactions and failure recovery. Everything else depends on these rules being correct and durable.

## Workflows

- [x] Persist board, group and item records
- [x] Rename an item and read it back after reconnect
- [x] Archive and restore a root or group
- [x] Share item revisions across Status/name writes and atomically retain final Status activity
- [x] Create Text definitions and save/clear/reopen typed Text cells through the shared clients
- [ ] Column values, cells and their validation
- [ ] Import, history and derived data storage

## Notes

Board, group, item, order, selection and lifecycle tables exist. Status columns/cells/labels, saved views and filters, automation records and name/Status activity also exist; the earlier claim that column and view storage were absent was stale.

2026-11-29: migration 22 preserves populated Status records while replacing the independent cell clock with the shared item revision. Known positive scalar baselines use the latest locked item; invalid/future baselines fail, no-ops keep the revision, and automatic effects use the same accepted revision. Original-to-final activity, field stamps and effects roll back together. Windows saved Done, Chrome cleared it, Android saved Stuck and displayed revisions 2–4 on one Sketch/Ink fixture; Chrome reload read Stuck. Focused store/host/GPUI checks passed. This earns a narrow 40→45% increase, not a complete cell or history port.

2026-11-29: migration 23 extends the existing Status records into one column/cell store, preserving populated IDs, labels and values. Text definitions retain stable create identity, ordering, width and revisions; reviewed metadata updates preserve cells/history. Text writes preserve spaces, normalize empty to null, enforce the reference app's 100,000 UTF-16-unit limit, share the item revision and atomically record final activity. Windows saved the reference value, Chrome cleared it, Android Enter saved ink at revision 4 and displayed Text activity 4/3/2; Windows and Chrome reread ink. Cold Windows unsubmitted/failed recovery and deliberate Retry were observed. Scoped draft discovery, missing-column Retry without writes, independent fresh drafts, ordered item writes and uncertain-create review pass focused tests. This earns 45→50%, with remaining UI differences recorded in the workflow register.

Other typed payloads and validation, complete column lifecycle/settings, system/imported column identity, atomic multi-column saves, import/provenance/checkpoint storage, broader history and derived/relationship storage remain unported. Text picker coverage, dialog placement, table chrome/density, realtime delivery and native-reference touch/rotation coverage remain incomplete. Continue the owner's foundation-to-100% task with the shared Numbers-column journey.
