---
id: columns
name: Columns and cells
order: 5
percent: 22
code: crates/board/src/columns, crates/board/src/store/columns.rs, crates/mobile-edit-host/src/columns.rs, crates/mobile-edit-host/src/column_cells.rs, crates/mobile-edit-host/src/web_session.rs, crates/mobile-edit-client/src/status.rs, crates/mobile-edit-client/src/columns.rs, crates/boardcraft-ui/src/status_labels.rs, crates/boardcraft-ui/src/status_palette.rs, crates/boardcraft-ui/src/groups/status_column.rs, crates/boardcraft-ui/src/groups/status_column, crates/boardcraft-ui/src/groups/columns.rs, crates/boardcraft-ui/src/groups/text_cell.rs
---
# Columns and cells

Every column type: setup, defaults, validation, editors, display, formulas, linked items and file cells. The same rule serves direct edits, batch writes and imports.

## Workflows

- [x] Item name cell
- [ ] Status, date, people, number and text columns
- [ ] Link, location and country columns
- [ ] Formula and derived columns
- [ ] File cells and previews
- [ ] Validate, clear and reload every type

## Notes

2026-11-29: Numbers extends the shared Text editor and retained journal, including typed orphan recovery, lexical validation, Enter/blur save, Escape cancellation and exact accepted-value group totals. The picker/form offers Text and Numbers, with Numbers/160 defaults; reviewed creation cannot silently convert an already accepted column type. Windows creation/save, Chrome validation/negative/clear, Android visible 12.50 entry/Enter/keyboard dismissal and cross-client rereads were observed on one fixture. The total 10.25 matches the reference app; final rebuilt clients reopened a copied review fixture and Android displayed Numbers activity 4/3/2. A live clipped/overpainted error panel was corrected to source width 240 and elevated drawing, then checked again in Chrome. Shared GPUI 92 plus one example, exact DTO/sum 5 and typed host 5 pass. Columns 20→22%, Foundation 50→52%; neither Numbers nor the whole area is complete. Decimal keyboard presentation, exact server precision-error copy, the reference app's scale-only ACK/reload discrepancy, source mobile observations and full column lifecycle/settings remain open.

2026-11-29: shared Text-column creation, whitespace-preserving edit, clear, retained draft/failure recovery and accepted-value history are connected on Windows, browser and Android. The final common fixture observed native revision 2, browser clear 3, Android Enter/keyboard dismissal 4, native/browser rereads and Android Text activity 4/3/2. Stable definition replay/review, scoped orphan recovery and first-frame compact geometry pass focused GPUI checks; the full shared suite passes 87 tests plus one example. The existing Rust Android IME adapter now routes committed Enter/Done through the focused GPUI input instead of silently dropping the newline. Foundation is 50% and Columns is 20%; this does not close every column type or the remaining Status-label checks. Only Text is offered by the new column picker. Exact dialog centering, source table chrome/density, other types/settings/lifecycle, native reference Text observations and rotation remain open.

Status exists in the Rust clients, with authorized rules and the shared item revision introduced by foundation migration 22. Windows/browser have two-column palettes, selected/empty states, always-visible Clear value, no-op dismissal, focus restoration and in-cell saving feedback. A live browser conflict reread retained the newer Done value without replaying the stale Working on it choice; clearing then showed an empty cell. Cross-client reads observed shared saves. Focused host checks cover signed browser access, set/replace/clear, conflict, Viewer denial and revocation. Connected Android label-metadata editing is now observed in the preserved companion. See the workflow register for current evidence and limits.

Selection now exposes Change label… → Status → Choose label across Windows, Rust/WASM and Android. It reuses per-cell revisions and write authorization, includes hidden selected IDs, skips unchanged values, retains successful writes and names failed items, and rereads uncertain results without replay. Browser retry targets the failed item; Windows requires choosing a label again after review. Computer Use verified browser partial success/retry/Clear and Windows two-conflict recovery, deliberate retry, Clear and Escape. Cross-client reload confirmed persistence. A live Windows accessibility-ID collision was fixed and covered by a two-conflict regression. Android builds and runs to sign-in; its connected bulk journey remains unverified.

The earlier 17% estimate credited observed Windows and connected Android label management alongside Windows/browser Status and selection evidence. The Owner editor, per-column persistence, configured default metadata, autosave/new labels and local draft recovery are implemented. Windows has name/default-color/new-label, restart, failure and Escape/focus evidence; browser reads confirmed shared metadata and retained selection/Add item drafts. Android touch saved Mobile/yellow and resumed through Home/app-drawer. Signed-in reference Android app 0.1.5 now runs against localhost:5078 and proved automatic save of valid recovered drafts on editor mount. The earlier strict Retry gate misapplied bulk-cell recovery rules and has been corrected and verified across all three clients; in-session failure still retains drafts and Retry. Android's equal final half-row and browser Custom hex save were observed. Status-label Enter needs a fresh live check after the Text IME correction. Remaining gaps: native Back delivery; Android New label/Custom touch; untouched virtual-default ordering; Kit Custom chooser/palette retention; exact dimensions, summaries and other column types. Unoptimized Android rendering requires process-local opt1 and Windows uses the existing 8MB debug stack workaround. Null displays configured default metadata; both the default choice and Clear write null. Kit exposes checked state rather than source aria-selected metadata. See the newest workflow entry for current checks and runtime limits.
