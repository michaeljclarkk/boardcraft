---
id: ui
name: UI components
order: 12
percent: 48
code: crates/boardcraft-ui, crates/desktop/src, crates/web/src, android/src
---
# UI components

GPUI Kit controls, layout, theme, dialogs, keyboard and focus. The entire shared application UI lives in `boardcraft-ui`: screens, composition, retained drafts, controls and platform presentation conditions. Windows and browser present the reference app's desktop layout; Android presents the reference mobile app's phone screens from the same components.

## Workflows

- [x] Board list, main table and group headers
- [x] Inline item rename with focus and cancel
- [x] Dialogs for group fields and selection move
- [ ] Full theme, density and typography parity
- [ ] Menus, tooltips and keyboard shortcuts
- [ ] Empty, loading and error states everywhere

## Notes

2026-12-01: persistent full-application entry consolidation is live-verified. Bare UUID/connect/browse mount the same Workspace; Workbench/Row/direct-store recovery/seed/legacy-only tests are deleted, with no fallback. Current Windows/Trunk browser/signed Android ran on existing Review `9556925d-ab54-4ad5-b093-a1356a437836`, loopback5085/public schema, without a fixture seed. Windows ordinary Files creation/Status Done, Chrome Artwork view save/reload, fresh Windows saved-view/activity reads and Android full-table/automation/auxiliary/Files surfaces were observed. Server restart retained accepted data; Windows Notifications/Android People errors stayed on-screen and explicit Retry recovered. Workspace13/native-session3/CLI2/host6/packager2 and builds/checks/formatting pass. One existing private Android signer produced two APKs; second `install -r` preserved sign-in. UI remains48%: empty automation/inbox, every typed editor/action, uploads/lifecycle, realtime, mobile pan/clipping/theme/keyboard and full reference parity remain incomplete. Agent IDs and precise evidence/limits are in the progress log and workflow register.

2026-11-29: the existing shared column picker/form and retained cell owner now include Checkbox/160, centered semantic controls, pointer blur and keyboard Space, pending latest-choice preview and deliberate Retry/Dismiss. Windows, Chrome and Android exercised the same board concurrently; accepted values survived rejected choices, browser reload retained failure, and Android touch saved without opening a keyboard. UI 47→48% credits these observed controls, not complete screen composition. Cold failure reason, connection modal/offline state, existing table/dialog/activity density and intermittent frozen-name paint remain gaps.

2026-11-29: existing application screens, retained state and interaction handlers now live once in `boardcraft-ui`; Windows, browser and Android mount that implementation. Old client render trees were deleted. Mobile density, frozen-name geometry, dock visibility and glyph fallbacks are shared presentation conditions; any host may enable the dock. Computer Use ran all three clients concurrently on the same disposable Review board, observed the common table and automation panel, and confirmed Windows disable / Android enable and update / browser and Windows rereads of the same rule revisions. Android also opened history, recipe details, the edit wizard and notification composer. Shared control tests cover focus, recovery, cancellation, targeted realtime updates and presentation conditions. UI 43→47% credits these visible shared journeys, not code movement. Full source theme/density, system Back/IME and every auxiliary route remain unverified; historical observations below describe earlier builds.

2026-11-28 continuation: Windows and browser now initialize the reference Night palette with blue commands and charcoal table surfaces. Browser selection overlays the table without resizing it. Windows Share is in the title row, board utilities/link entry are compact, and group names retain their colour for Members. Computer Use observed these surfaces on matched visible board content; Windows and browser shared the same disposable board identity. Windows automatic <=700px drawer and same-board draft retention passed GPUI interaction tests, but an exact-size Windows live comparison could not be completed. Android horizontal/frozen-name geometry is implemented and built; its updated connected table remains unverified after the prior host expired. Estimate 43% credits observed desktop/browser work only; native Main table Windows 45%, Android remains 38%. Earlier estimates below describe the prior slice.

Windows, WASM and Android use shared Rust board chrome. Windows/WASM now compose `BoardSelectionBar` below the scrolling table, with a count tile, Archive, Delete, Move to and Clear, restored dialog focus and embedded action icons. Android uses `BoardFindDock` and a Rust native filter dialog with status/group choices, delayed preview, Apply/Close retention and Discard restoration. Its grouped touch rows expose name editing, Status and activity within the phone width. Android uses visible text indicators where its host has no SVG assets. No second view layer was added.

The area estimate increased from 38% to 42% on 2026-11-28 for observed bottom selection actions/focus in Windows and Chrome, connected Android groups/collapse/search/hidden selection/Home, filter Apply/Discard/Close/reload, and blank-name correction/retry. Search accepts the latest query after 250ms on Windows/WASM and the native dock's combined 350ms on Android; overlong UTF-16 input retains prior results. Filter preview uses the native source's 200ms debounce. Exact timings are code/test evidence, not screenshot measurements. See [observations](../docs/workflows.md).

Native Main table estimates: **Windows 44%; Android 38%**, up from 40% and 30%. These are conservative screen-level port estimates, not measured percentages of the entire native applications or all MAUI components. Workflow, UI and UX parity are all required. Full selection actions, theme/density, configured columns, native footer/navigation, persisted/advanced filters, item/update composer, Android focus-loss save, conflict/offline recovery and Back/resume remain open. The separate reference app native mobile-app comparison has not run. These native estimates are not averaged to calculate the area percentage.

Reference Chrome, final Rust Chrome and final Rust Windows used 681×1025 outer windows, with the Windows sidebar manually collapsed. Disposable Rust data matched Software Development / boardcraft test / New group / Sketch / Ink, with native Ink Stuck; Android's rename check then saved `ink`, also visible in Windows. The clients used different data identities, browser Status remains absent, and browser decoration changes the content height: full same-fixture and pixel parity are not claimed. Source review confirms the MAUI mobile board is a horizontally scrolling table with a capped frozen name column; the current Rust phone layout is not yet that geometry.
