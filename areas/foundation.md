---
id: foundation
name: Foundation: database and store
order: 1
percent: 54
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
- [x] Persist exact Numbers values, typed clears and captured activity across the shared clients
- [ ] Column values, cells and their validation
- [ ] Import, history and derived data storage

## Notes

Board, group, item, order, selection and lifecycle tables exist. Status columns/cells/labels, saved views and filters, automation records and name/Status activity also exist; the earlier claim that column and view storage were absent was stale.

2026-11-29: scale-only Numbers edits now match the accepted/durable distinction observed in Reference. A different canonical spelling advances the item revision/stamp and drives automation conditions/cascades, while numeric equality leaves the stored cell row, scale and clock untouched. The ACK projects the accepted scale; ordinary reads/history use durable values. On common viewer 63278, board `cd529f1a-1bbb-42a5-a92e-3c9982eeb292`, Windows, Chrome and Android each submitted 12.500 and settled back to 12.50. SQL confirmed item/stamp revisions 5/6/7, unchanged cell revision 4 and physical row version, no Numbers history, total 10.25 and preserved Text/Status. Android Enter dismissed its keyboards and Activity showed zero changes. Focused PostgreSQL 1, typed host 6, shared GPUI reconciliation 1 and board Clippy pass. This earns only 53→54%; the remaining typed store and UI scope is still open.

2026-11-29: precise Numbers rejections now distinguish malformed/overflowing values from values requiring rounding, using the reference app's preservation advice. The bounded 422 contract reaches the same retained editor on Windows, Chrome and Android. All three showed the rounding banner, deliberately retried and dismissed it on common board `e96130bf-6626-4703-8ffc-cd5a2511b4bd`, viewer 52342. Android Enter dismissed the keyboard. Independent SQL confirmed unchanged 12.50/-2.25/total 10.25, item/cell/field revisions 4/2, no Numbers history and preserved Text/Status. Shared mobile insets match the reference's 16px/0px; short values, totals and recovery controls remain reachable while panning. Core decimal 3, focused PostgreSQL 1, typed host 5, client 7, final TextCell 11 and normal-frame geometry/hit checks pass. This earns only 52→53%, with complete Numbers and foundation parity still open.

2026-11-29: migration 22 preserves populated Status records while replacing the independent cell clock with the shared item revision. Known positive scalar baselines use the latest locked item; invalid/future baselines fail, no-ops keep the revision, and automatic effects use the same accepted revision. Original-to-final activity, field stamps and effects roll back together. Windows saved Done, Chrome cleared it, Android saved Stuck and displayed revisions 2–4 on one Sketch/Ink fixture; Chrome reload read Stuck. Focused store/host/GPUI checks passed. This earns a narrow 40→45% increase, not a complete cell or history port.

2026-11-29: migration 23 extends the existing Status records into one column/cell store, preserving populated IDs, labels and values. Text definitions retain stable create identity, ordering, width and revisions; reviewed metadata updates preserve cells/history. Text writes preserve spaces, normalize empty to null, enforce the reference app's 100,000 UTF-16-unit limit, share the item revision and atomically record final activity. Windows saved the reference value, Chrome cleared it, Android Enter saved ink at revision 4 and displayed Text activity 4/3/2; Windows and Chrome reread ink. Cold Windows unsubmitted/failed recovery and deliberate Retry were observed. Scoped draft discovery, missing-column Retry without writes, independent fresh drafts, ordered item writes and uncertain-create review pass focused tests. This earns 45→50%, with remaining UI differences recorded in the workflow register.

2026-11-29: migration 24 adds exact numeric payloads to the same column/cell identities, preserving populated Text and Status. Rust accepts only exactly representable 96-bit decimal coefficients and scale 0–28, without floating point or rounding. PostgreSQL enforces typed payloads, finite values and the same bounds. Numbers share item revisions, field stamps, automatic effects and captured history. First explicit null creates its cell; repeated null is a no-op, matching Reference. Windows created Numbers/160 and saved +001.2300 as 1.2300; Chrome rejected a grouped draft without writing, saved -2.25 on Ink and cleared Sketch; Android Enter saved 12.50 at Sketch revision 4 and dismissed the keyboard. All clients reread the values and exact total 10.25; independent SQL confirmed history and preserved Text/Status. Final rebuilt clients reopened a copied review fixture, and Android displayed Numbers activity 4/3/2. Store 7, core decimal 2, typed host 5, client 5 and shared UI 92 plus one example passed. This earns only 50→52%, not complete Numbers or foundation parity.

Numbers still uses the general Android keyboard; The Owner explicitly chose to keep this gap recorded and leave compatibility tooling unchanged. Native-reference touch/rotation remains unverified: the reference app currently cannot load its saved server, including after Retry. Windows/Chrome live checks also exposed intermittent missing frozen-name/checkbox paint after pan/input; interaction restores it, while focused normal-frame geometry and hit tests pass. This remains unresolved, not verified parity. Other typed payloads and validation, complete column lifecycle/settings, system/imported column identity, atomic multi-column saves, import/provenance/checkpoint storage, broader history and derived/relationship storage remain unported. Picker coverage, dialog placement, table chrome/density, realtime delivery and native-reference observations remain incomplete. Continue the owner's foundation-to-100% task with the shared Checkbox-column journey, keeping the recorded Numbers UI/recovery gaps open.
