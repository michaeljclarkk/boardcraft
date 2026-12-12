---
id: ui
name: UI components
order: 12
percent: 52
code: crates/boardcraft-ui, crates/desktop/src, crates/web/src, android/src
---
# UI components

GPUI Kit controls, layout, theme, dialogs, keyboard and focus. The entire shared application UI lives in `boardcraft-ui`: screens, composition, retained drafts, controls and platform presentation conditions. Windows and browser present the reference app's desktop layout; Android presents the reference mobile app's phone screens from the same components.

## Data display standard

Use visible-range rendering for shared data displays across Windows, browser and Android. This applies to connected board views, embedded boards, tables, search results, inboxes and other data lists. Build rows and cells for the viewport and a small buffer around it. Use one scroll owner for grouped layouts, a variable-height list for mixed row heights, and resolve visible columns before building cells. Keep fixed lanes aligned with their headers.

For displays that load values in windows, reserve geometry from the structure response, request the first visible window when the display opens and prefetch adjacent windows. Show ghost rows for unresolved slots and the reference empty state for confirmed empty results. Keep accepted values visible during refresh and discard stale responses after board, view, query or filter changes.

Keep idle cells lightweight. Mount the full editor for the active cell and key drafts and actions by record and column ID. Preserve keyboard, pointer, touch and accessibility behavior. Check scroll performance with the same fixture in the optimized Release build and record loaded and unresolved results separately.

## Workflows

- [x] Board list, main table and group headers
- [x] Inline item rename with focus and cancel
- [x] Dialogs for group fields and selection move
- [ ] Full theme, density and typography parity
- [ ] Menus, tooltips and keyboard shortcuts
- [ ] Empty, loading and error states everywhere

## Notes

2026-12-12 — **51 →52%** for the shared core item Updates surface: one retained composer/timeline with desktop and mobile conditions, root/reply/edit drafts, real mutations, conflict review, loading/error states and Back/focus recovery. Windows, Chrome and dedicated5556 use the same implementation; focused item checks19 pass. Rich authoring, complete card/toolbar geometry, source-mobile visual comparison and all-tab phone dock authoring remain open. [Evidence](../docs/workflows.md#2026-12-12--core-item-updates-and-replies).

2026-12-02 — UI 50→51% credits the authorized Content metadata, working asset filters and read-only Collaborators on Windows and in the integrated browser. The native and browser clients use the same shared desktop view. The phone presents its workspace board list. See the [workflow register](../docs/workflows.md) for observed data and remaining differences.

2026-12-02 — UI 49→50% credits the shared My Work mobile and desktop presentations, the retained item navigation, and the visible loading, empty and conflict recovery paths. Desktop spacing, drawer features and Android detail editing have open gaps. See the [workflow register](../docs/workflows.md).

2026-12-02: the shared settings screen now presents the desktop Profile modal on Windows and browser. The top-right account menu follows the reference app's desktop placement, with working Profile, Notification settings, Change theme and Log out actions and the requested inactive links. Desktop Manage workspace reuses the authorized board catalogue, workspaces, recents and favorites. Read-only profile and region details, workspace metadata and collaborator gaps, and the reference comparison are recorded in the workflow register. UI remains 49%.

2026-12-02: the one shared App Settings screen (`crates/boardcraft-ui/src/settings.rs`) landed with real subpages and a retained notification-preference draft: profile, connection card, Account, Language, Notification Settings (root/categories/Advanced), the theme bottom sheet, the reference `Unavailable`/`Private build` policy rows with the `Not configured` notice, and the Support & Feedback block. Theme state now carries the stored preference plus the resolved palette; the platform appearance reaches the host so `system` follows the device, and applying a choice updates the shared palette and the Kit theme for every screen that draws with it. Controls are Kit Button/Input/Switch/Sheet with Lucide `IconName` icons (the Android shell's selected asset list was extended). The screen is presented only by the Mobile shell; Windows and Chrome keep the desktop layout. UI 48→49% credits the verified screen and its states, not the deferred Pal/Trash/Archive/support/deep-link destinations.

2026-12-01: persistent full-application entry consolidation is live-verified. Bare UUID/connect/browse mount the same Workspace; Workbench/Row/direct-store recovery/seed/legacy-only tests are deleted, with no fallback. Current Windows/Trunk browser/signed Android ran on existing Review `9556925d-ab54-4ad5-b093-a1356a437836`, loopback5085/public schema, without a fixture seed. Windows ordinary Files creation/Status Done, Chrome Artwork view save/reload, fresh Windows saved-view/activity reads and Android full-table/automation/auxiliary/Files surfaces were observed. Server restart retained accepted data; Windows Notifications/Android People errors stayed on-screen and explicit Retry recovered. Workspace13/native-session3/CLI2/host6/packager2 and builds/checks/formatting pass. One existing private Android signer produced two APKs; second `install -r` preserved sign-in. UI remains48%: empty automation/inbox, every typed editor/action, uploads/lifecycle, realtime, mobile pan/clipping/theme/keyboard and full reference parity remain incomplete. Agent IDs and precise evidence/limits are in the progress log and workflow register.

2026-11-29: the existing shared column picker/form and retained cell owner now include Checkbox/160, centered semantic controls, pointer blur and keyboard Space, pending latest-choice preview and deliberate Retry/Dismiss. Windows, Chrome and Android exercised the same board concurrently; accepted values survived rejected choices, browser reload retained failure, and Android touch saved without opening a keyboard. UI 47→48% credits these observed controls, not complete screen composition. Cold failure reason, connection modal/offline state, existing table/dialog/activity density and intermittent frozen-name paint remain gaps.

2026-11-29: existing application screens, retained state and interaction handlers now live once in `boardcraft-ui`; Windows, browser and Android mount that implementation. Old client render trees were deleted. Mobile density, frozen-name geometry, dock visibility and glyph fallbacks are shared presentation conditions; any host may enable the dock. Computer Use ran all three clients concurrently on the same disposable Review board, observed the common table and automation panel, and confirmed Windows disable / Android enable and update / browser and Windows rereads of the same rule revisions. Android also opened history, recipe details, the edit wizard and notification composer. Shared control tests cover focus, recovery, cancellation, targeted realtime updates and presentation conditions. UI 43→47% credits these visible shared journeys, not code movement. Full source theme/density, system Back/IME and every auxiliary route remain unverified; historical observations below describe earlier builds.

2026-11-28 continuation: Windows and browser now initialize the reference Night palette with blue commands and charcoal table surfaces. Browser selection overlays the table without resizing it. Windows Share is in the title row, board utilities/link entry are compact, and group names retain their colour for Members. Computer Use observed these surfaces on matched visible board content; Windows and browser shared the same disposable board identity. Windows automatic <=700px drawer and same-board draft retention passed GPUI interaction tests, but an exact-size Windows live comparison could not be completed. Android horizontal/frozen-name geometry is implemented and built; its updated connected table remains unverified after the prior host expired. Estimate 43% credits observed desktop/browser work only; native Main table Windows 45%, Android remains 38%. Earlier estimates below describe the prior slice.

Windows, WASM and Android use shared Rust board chrome. Windows/WASM now compose `BoardSelectionBar` below the scrolling table, with a count tile, Archive, Delete, Move to and Clear, restored dialog focus and embedded action icons. Android uses `BoardFindDock` and a Rust native filter dialog with status/group choices, delayed preview, Apply/Close retention and Discard restoration. Its grouped touch rows expose name editing, Status and activity within the phone width. Android uses visible text indicators where its host has no SVG assets. No second view layer was added.

The area estimate increased from 38% to 42% on 2026-11-28 for observed bottom selection actions/focus in Windows and Chrome, connected Android groups/collapse/search/hidden selection/Home, filter Apply/Discard/Close/reload, and blank-name correction/retry. Search accepts the latest query after 250ms on Windows/WASM and the native dock's combined 350ms on Android; overlong UTF-16 input retains prior results. Filter preview uses the native source's 200ms debounce. Exact timings are code/test evidence, not screenshot measurements. See [observations](../docs/workflows.md).

Native Main table estimates: **Windows 44%; Android 38%**, up from 40% and 30%. These are conservative screen-level port estimates, not measured percentages of the entire native applications or all MAUI components. Workflow, UI and UX parity are all required. Full selection actions, theme/density, configured columns, native footer/navigation, persisted/advanced filters, item/update composer, Android focus-loss save, conflict/offline recovery and Back/resume remain open. The separate reference app native mobile-app comparison has not run. These native estimates are not averaged to calculate the area percentage.

Reference Chrome, final Rust Chrome and final Rust Windows used 681×1025 outer windows, with the Windows sidebar manually collapsed. Disposable Rust data matched Software Development / boardcraft test / New group / Sketch / Ink, with native Ink Stuck; Android's rename check then saved `ink`, also visible in Windows. The clients used different data identities, browser Status remains absent, and browser decoration changes the content height: full same-fixture and pixel parity are not claimed. Source review confirms the MAUI mobile board is a horizontally scrolling table with a capped frozen name column; the current Rust phone layout is not yet that geometry.
