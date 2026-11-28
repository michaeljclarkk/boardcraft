---
id: columns
name: Columns and cells
order: 5
percent: 17
code: crates/board/src/columns, crates/mobile-edit-host/src/columns.rs, crates/mobile-edit-host/src/web_session.rs, crates/mobile-edit-client/src/status.rs, crates/boardcraft-ui/src/status_labels.rs, crates/boardcraft-ui/src/status_palette.rs, crates/boardcraft-ui/src/groups/status_column.rs, crates/boardcraft-ui/src/groups/status_column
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

Status exists in the Rust clients, with authorized rules and independent cell revisions. Windows/browser have two-column palettes, selected/empty states, always-visible Clear value, no-op dismissal, focus restoration and in-cell saving feedback. A live browser conflict reread retained the newer Done value without replaying the stale Working on it choice; clearing then showed an empty cell. Cross-client reads observed shared saves. Focused host checks cover signed browser access, set/replace/clear, conflict, Viewer denial and revocation. Connected Android label-metadata editing is now observed in the preserved companion. See the workflow register for current evidence and limits.

Selection now exposes Change label… → Status → Choose label across Windows, Rust/WASM and Android. It reuses per-cell revisions and write authorization, includes hidden selected IDs, skips unchanged values, retains successful writes and names failed items, and rereads uncertain results without replay. Browser retry targets the failed item; Windows requires choosing a label again after review. Computer Use verified browser partial success/retry/Clear and Windows two-conflict recovery, deliberate retry, Clear and Escape. Cross-client reload confirmed persistence. A live Windows accessibility-ID collision was fixed and covered by a two-conflict regression. Android builds and runs to sign-in; its connected bulk journey remains unverified.

Estimate 17% credits observed Windows and connected Android label management alongside Windows/browser Status and selection evidence. The Owner editor, per-column persistence, configured default metadata, autosave/new labels and local draft recovery are implemented. Windows has name/default-color/new-label, restart, failure and Escape/focus evidence; browser reads confirmed shared metadata and retained selection/Add item drafts. Android touch saved Mobile/yellow and resumed through Home/app-drawer. Signed-in reference Android app 0.1.5 now runs against localhost:5078 and proved automatic save of valid recovered drafts on editor mount. The earlier strict Retry gate misapplied bulk-cell recovery rules and has been corrected and verified across all three clients; in-session failure still retains drafts and Retry. Android's equal final half-row and browser Custom hex save were observed. Remaining gaps: Rust IME Enter dismissal; native Back delivery; Android New label/Custom touch; untouched virtual-default ordering; Kit Custom chooser/palette retention; exact dimensions, summaries and other column types. Unoptimized Android rendering requires process-local opt1 and Windows uses the existing 8MB debug stack workaround. Null displays configured default metadata; both the default choice and Clear write null. Kit exposes checked state rather than source aria-selected metadata. See the newest workflow entry for current checks and runtime limits.
