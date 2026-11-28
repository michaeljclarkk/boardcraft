---
id: foundation
name: Foundation: database and store
order: 1
percent: 45
code: crates/board/src/store, crates/board/migrations
---
# Foundation: database and store

Schema, migrations, board/group/item persistence, transactions and failure recovery. Everything else depends on these rules being correct and durable.

## Workflows

- [x] Persist board, group and item records
- [x] Rename an item and read it back after reconnect
- [x] Archive and restore a root or group
- [x] Share item revisions across Status/name writes and atomically retain final Status activity
- [ ] Column values, cells and their validation
- [ ] Import, history and derived data storage

## Notes

Board, group, item, order, selection and lifecycle tables exist. Status columns/cells/labels, saved views and filters, automation records and name/Status activity also exist; the earlier claim that column and view storage were absent was stale.

2026-11-29: migration 22 preserves populated Status records while replacing the independent cell clock with the shared item revision. Known positive scalar baselines use the latest locked item; invalid/future baselines fail, no-ops keep the revision, and automatic effects use the same accepted revision. Original-to-final activity, field stamps and effects roll back together. Windows saved Done, Chrome cleared it, Android saved Stuck and displayed revisions 2–4 on one Sketch/Ink fixture; Chrome reload read Stuck. Focused store/host/GPUI checks passed. This earns a narrow 40→45% increase, not a complete cell or history port.

Generic column definitions, other typed cell payloads and validation, atomic multi-column saves, import/provenance/checkpoint storage, broader history and derived/relationship storage remain unported. Activity presentation, mobile frozen-column geometry, realtime Status delivery and source-exact dimensions remain open. Continue the owner's foundation-to-100% task through the shared Text-column journey next.
