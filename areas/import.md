---
id: import
name: Import and export
order: 14
percent: 100
code: crates/board/src/store/item_import, crates/board/src/store/monday, crates/boardcraft-ui/src/workspace/item_import.rs, crates/mobile-edit-host/src/item_import.rs, crates/mobile-edit-client/src/item_import.rs
---
# Import and export

Spreadsheet and archive import, mapping, progress, cancellation, retry and publication. Reject bad input without exposing partial results.

## Workflows

- [x] Upload a device ZIP and select a complete export from the inbox
- [x] Verify failed account import history and retry in the shared UI
- [x] Verify successful imports in the new history view
- [x] Browse exported files and review the roster on Windows and browser as an owner
- [x] Stream individual archive entries up to 4 GiB on Windows
- [x] Import a board from CSV without duplicates
- [x] Map columns and resolve links
- [x] Cancel and retry an offline account import
- [x] Pause and resume a running account import
- [x] Create a new board directly from a spreadsheet
- [x] Export and re-import the same board
- [x] Keep history separate from editable current state

## Notes

2026-12-18 — The Owner confirmed that Tuesday Android has no account import screen. Exclude it and its history, archive downloads and roster from Android parity. Keep normal spreadsheet import and item attachments separate. The Windows entry limit matches the ZIP importer's 4 GiB cap. The browser retains its existing 50 MiB download limit. The Owner reported a successful large account import on another workstation. [Checks and limits](../docs/workflows.md#2026-12-18--desktop-account-imports).

2026-12-18 — The Owner included both completed-run controls. [Live synthetic export and limits](../docs/workflows.md#2026-12-18--completed-account-imports-and-recovery-search).

2026-12-18 — The Owner expanded the file import scope to include device ZIP upload, server inbox selection and import history. This supersedes the earlier inbox-only scope. Live Monday API import and sync remain excluded. [Current checks](../docs/workflows.md#2026-12-18--account-zip-upload-and-mobile-quick-find).

2026-12-17 — The owner counts offline Monday account ZIPs, user consolidation, team membership, account administration and login setup, relationships, attachments, separate history, CSV and Excel round trips, mapping, duplicate handling, progress, cancellation and recovery. The Monday account export ZIP is the sole Monday source. Existing boards can be skipped with their local edits intact or the entire run can stop for review. The owner's ZIP published 96 boards in a separate database. Windows, WASM and Android opened imported data after restart. A repeat skipped all 96 boards.

The original archive is retained separately from current board values. Report empty and unlinked files and keep them in that ZIP. Match roster members by normalized email, and leave ambiguous names unassigned. New directory identities start inactive.

The owner also requires Pause and Resume for running account imports and direct creation of a board from a spreadsheet. Pause holds the current import at a progress checkpoint. Cancel rolls back the transaction. A server restart requires retry. For a spreadsheet, choose New private board in this workspace on the mapping screen, enter a name and select the source for Item. The remaining columns default to new text columns and can be skipped.

An existing-board CSV/TSV item import exists in `crates/board/src/store/item_import` with upload, preview, mapping validation, Add/Skip/Update duplicate handling and an atomic receipt. 2026-12-04 added durable processing: Ready → Queued → Running → Completed/Failed, a two-minute claim lease with expired-lease recovery, progress/receipt fields, the `run-board-imports` recurring job and an after-commit nudge from the GraphQL apply. A stale board fails the import with its review message and can be re-reviewed and queued again. Live imports completed two and then two more rows on a scratch board; the second was queued while the server was stopped and completed by the recurring worker after restart.

The shared import form includes XLSX worksheet selection, CSV and Excel downloads, an owner-only server inbox import, progress, cancellation and retry. See the [verification record](../docs/workflows.md#2026-12-17--offline-account-import).
