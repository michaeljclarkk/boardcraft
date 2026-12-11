---
id: views
name: Views and charts
order: 6
percent: 28
code: crates/board/src/views.rs, crates/boardcraft-ui/src/groups/views.rs, crates/boardcraft-ui/src/groups/map.rs, crates/boardcraft-ui/src/session.rs
---
# Views and charts

Saved views, filters, sorting, grouping, chart settings and forms. Shared and personal settings stay distinct.

## Workflows

- [x] Save and reopen a view
- [ ] Filter, sort and group
- [ ] Chart settings and drill-down
- [ ] Form configuration and submission
- [ ] Share a view without granting access
- [ ] All supported views.

## Notes

2026-12-11: Kanban now uses the same shared `ViewScreen` as Map, canonical settings/filters, personal drafts and revision review. Windows, Chrome and the dedicated Pixel displayed the linked Venues fixture's Working on it/Done/Stuck/Blank counts 0/0/1/4. Native status drag and Alt-arrow changes, lane creation/archive, item return, Me filtering, hidden People preview/Discard and cross-client shared saves were observed. A stale revision 3 save against revision 4 retained the draft; expanded review scrolled to a working Discard, and the original all-column settings were restored at revision 5. Browser entry text survived reload; Android text survived a signed update/cold restart and its keyboard Enter created one card, subsequently archived. Final Windows/WASM/signed Android builds pass, as do 15 focused shared checks, the client operation check and Kanban/Map HTTP checks. Views **20 → 28%** after these observations. Remaining Kanban gaps include profile-image avatars and unverified touch card dragging/drag-over appearance; full shell geometry and broader catalogue/presets/creation/order/defaults, Calendar/Timeline/Gantt/Charts/Forms remain open. [Kanban evidence](../docs/workflows.md#2026-12-11--kanban-on-the-linked-demo-boards). Concurrent `/root/kanban_ui` and `/root/kanban_platform`, with owner-authorized `/root/views_rules`, all GPT-6.1 Sol high.

2026-12-11: offline Map runs in the one shared Rust UI on Windows, Chrome and Android, whose Tuesday reference exposes Map. Matching Venues/Contacts fixtures have five venues, three contacts, two Location columns and eight directed links. Four points, clusters, exact-coordinate details, retained item/relationship return, Me/AND/OR filters (1/0/2), Discard, shared revision checks and personal drafts were verified. Native Sort/Columns/Group by share the canonical settings record; source desktop Map intentionally exposes Person/Filter/Settings. Grouping, sorted copy, view-hidden Location, note review, unavailable Location and stale-save recovery were exercised.

The local unmodified 44,417,443-byte PMTiles archive contains zooms 0–6; overzoom adds no street detail. `gpui-maps` was evaluated but conflicts with the application's exact GPUI/WASM pins. `pmtiles` without network defaults and `mvt-reader` decode the background in Rust, using local fonts/attribution and no tile/sprite/geocoding requests. Query/permissions/privacy/duplication checks include 9,002 points and rejection beyond 10,000 candidates.

Native input now uses original event times, fixing Michael's “spins the whole globe very fast” report. He verified w flicks coast briefly and settle, and final Windows Shift-drag shows a dotted rectangle and zooms on release. Source/live checks also cover pinch, double-click/tap, cold fit, fresh full-screen fit, restored camera/details, native Filters Back versus full-screen navigation, exact Figtree 2.002 weights and modal corners. Final AB raw Discard, review, Location selector and Apply work over the canvas; only the active same-name Map is marked. Source-audit fixes cover report/loading order, note banners, recovery action, retained hidden selection/page and real semantic item links.

Focused GPUI/rule checks, Windows and signed Android AB builds pass; AB is 165,446,200 bytes and installed in place only on the verified dedicated Pixel. The earlier Map WASM `boardcraft-web-ae090af6b0390a99_bg.wasm` is 171,703,671 bytes and served by the rebuilt persistent host. Final Chrome verified four points, full-screen camera restoration, setup recovery, retained plain-link item return and middle-click opening the correct board/item URL in a separate tab. Both workspaces use the same prepared pinned Rust GPUI core; no registry edits or second UI. Standalone SDK tests were not admitted by their excluded-workspace dev-dependencies. Android commits native Back via an Activity predictive-back opt-out; gesture animation parity is not claimed.

The requested dark-mode follow-up is implemented in the existing theme palette only: dark cartography for Ink/Dusk, original light cartography for Paper, using the same offline vector archive and geometry cache. Windows/Chrome dark maps and Pixel Paper → Ink → Paper were observed, including readable regional labels/roads and cluster selection. Both existing focused theme checks and all three builds pass. Latest WASM is `boardcraft-web-75faca2b2a60d060_bg.wasm` (171,704,676 bytes); signed AC is 165,446,200 bytes. The original Pixel Paper preference was restored. Concurrent `/root/map_ui` and read-only `/root/map_platform`; no extra tiles, settings, dependencies or adapter changes. No additional parity percentage credit.

Remaining: full desktop shell geometry; OS-specific link context/download/window disposition; broader saved-view catalog/creation/order/defaults (including native five-entry footer clipping); other supported views, chart settings and forms. Regional offline data has no street detail. Views **13 → 20%**, overall **53%**, remains conservative. [Workflow evidence](../docs/workflows.md#2026-12-11--offline-map-on-linked-demo-boards). Concurrent `/root/map_ui` and `/root/map_platform`, plus owner-authorized read-only `/root/map_research`. Michael authorized committing and pushing the verified Map slice, including its necessary manifest/dependency and SDK preparation changes, on 2026-12-11.

2026-11-28: personal presets now persist title search, Status/Blank and physical-group choices. Windows and browser have delayed preview and explicit draft recovery; Android saves the same contract. Windows live verification saved Stuck review, restarted, reopened and applied it; Blank replaced the label filter and Discard restored Stuck. Browser live preview/Escape retention passed, but saving/reopening is not yet graphically verified because Chrome requested clipboard permission. Thirty native and twenty-nine web GPUI tests, cross-client PostgreSQL privacy/permissions/reopen checks, WASM build and Android target Clippy/build passed. Android companion was updated without resetting data; connected verification awaits sign-in. Shared presets are readable, not editable/shareable here. Advanced expressions, sorting, derived grouping, active/default view persistence, source draft-review/save-to-view flow and exact popover presentation remain open. Views 13%; no full parity claim.

The first slice saves a named item-title filter as a personal view in PostgreSQL, lists shared and personal views when a board opens, and applies the filter to the main table. Windows browse verified Apply filter, Clear filter (Enter and the buttons), Save view, reopening the board, reopening the app and applying the saved view again. Android lists and applies views; its display was not observed on a device. Browser UI, sorting/grouping, chart forms, sharing a view and UI parity with the reference remain open. In this session the debug desktop build overflowed the default 1 MB main-thread stack while drawing any board, including unmodified HEAD code; with an 8 MB link stack it rendered normally. That pre-existing build issue is not fixed here.
