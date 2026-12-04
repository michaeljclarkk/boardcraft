---
id: import
name: Import and export
order: 14
percent: 5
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

An existing-board CSV/TSV item import exists in `crates/board/src/store/item_import` with upload, preview, mapping validation, Add/Skip/Update duplicate handling and an atomic receipt. 2026-12-04 added durable processing: Ready → Queued → Running → Completed/Failed, a two-minute claim lease with expired-lease recovery, progress/receipt fields, the `run-board-imports` recurring job and an after-commit nudge from the GraphQL apply. A stale board fails the import with its review message and can be re-reviewed and queued again. Live imports completed two and then two more rows on a scratch board; the second was queued while the server was stopped and completed by the recurring worker after restart.

This is only the existing-board spreadsheet slice. New-board import, Monday snapshot/capture import, export/re-import, cancellation/pause UI, relationship resolution and the full progress screen remain unported.
