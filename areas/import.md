---
id: import
name: Import and export
order: 14
percent: 30
code: crates/board/src/import, crates/desktop/src/import
---
# Import and export

Spreadsheet and archive import, mapping, progress, cancellation, retry and publication. Reject bad input without exposing partial results.

## Workflows

- [ ] Import a board from CSV without duplicates
- [ ] Map columns and resolve links
- [ ] Pause, cancel and retry an import
- [ ] Export and re-import the same board
- [ ] Keep history separate from editable current state

## Notes

2026-12-16 — Verified the Owner-approved single-board transfer on the persistent host. Read-only Monday capture is restricted to board data, referenced identities and original files. Match stored source identity, unique email or unique exact display name. New directory identities are inactive. The Owner approved local verification for multiple boards and the dashboard parent count. The two untyped chart views required local supplemental definitions based on read-only inspection. Those private definitions are outside Git. Multi-board resolution, account sync and the import management screens still require verification.

An existing-board CSV/TSV item import exists in `crates/board/src/store/item_import` with upload, preview, mapping validation, Add/Skip/Update duplicate handling and an atomic receipt. 2026-12-04 added durable processing: Ready → Queued → Running → Completed/Failed, a two-minute claim lease with expired-lease recovery, progress/receipt fields, the `run-board-imports` recurring job and an after-commit nudge from the GraphQL apply. A stale board fails the import with its review message and can be re-reviewed and queued again. Live imports completed two and then two more rows on a scratch board; the second was queued while the server was stopped and completed by the recurring worker after restart.

This is no longer only the existing-board spreadsheet slice. 2026-12-05 added Monday interoperability: `capture-monday-boards` reads the authorised source board with a bounded GraphQL transport, private resumable checkpoints and an immutable `source.zip`; `importMondaySnapshot` publishes groups, columns, items, typed cells and captured files into a new board and attaches it to the selected workspace; `connect-selected-monday-boards` resolves a persisted board set only after every member is terminal; `publish-scheduled-updates` writes due `scheduled_updates` intents as `item_updates`. The live capture produced 6,069 items and 9,270 updates, resumed from 127 checkpoints without another request, and published a board with 17 groups, 36 columns, 6,069 items and 24,775 cells.

Still open: new-board CSV and XLSX import, full Monday layout/group/parent rows, source people/teams as local identities, item updates/replies and files from the snapshot, delta sync, import-set relationship cells, pause/cancel/retry from a shared import screen, export/re-import, and the whole import UI. The capture wizard and progress screen are not built; the GraphQL capture/schedule mutations are the current product entry points. Mobile does not present these import screens.
