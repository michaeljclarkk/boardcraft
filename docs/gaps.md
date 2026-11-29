# Current gaps

Updated 2026-11-29. This is the short list of what is not done or not verified. A gap leaves this file when the running app shows it fixed, not when a test passes.

## UI parity

- **Numbers store milestone, 2026-11-29:** exact Numbers creation/save/clear/history and group totals are shared across Windows/browser/Android. The common write fixture observed Windows 1.2300, Chrome negative/clear, Android Enter 12.50 and native/browser rereads of total 10.25. Final rebuilt clients reopened a copied review fixture; Chrome validation wrapping and Android Numbers activity 4/3/2 were observed. Foundation 52%, Columns 22%, not complete. Remaining Numbers work: decimal keyboard hint (Android currently requests general text), precise server precision-rejection feedback, live cold recovery/orphan/uncertain-type permutations and native reference app touch/IME/rotation. The reference app's scale-only edit acknowledged 1.23000 but reloaded 1.2300; Rust currently persists the new scale. Resolve that observed behavior explicitly. Mobile pan still moves toolbar/group headings; at the end of its range a scalar's leading digits can sit beneath the frozen name, requiring another pan. Full source composition remains incomplete.

- **Foundation owner task, 2026-11-29:** Status revisions/transactions, Text and exact Numbers store milestones are verified through the shared Windows/browser/Android UI. Foundation is 52%, Columns 22%, not complete. Text cold Windows draft/failure recovery and deliberate Retry passed; Numbers has focused typed recovery coverage but its live permutations remain open. Remaining store scope: other typed validation, full column lifecycle/settings and system/imported identity, atomic multi-column saves, import provenance/checkpoints, broader history and derived/relationship storage. Full live orphan/uncertain-create/changed-extent permutations remain unobserved despite focused tests. Source activity tiles/relative ages/date sections/board log, picker coverage beyond Text/Numbers, dialog placement, table chrome/density, toolbar/group-heading panning and realtime delivery still differ. Native/reference Chrome outer dimensions matched at 673×888; exact screen composition remains incomplete. Native reference scalar IME/touch and rotation are unverified; rotating the preserved Rust companion returned to the launcher and app-only cold start restored its session. Finish the remaining Numbers input/recovery parity.

- **Shared-UI consolidation, 2026-11-29:** source consolidation and the simultaneous connected board/automation check are complete. All existing screens/state use `boardcraft-ui`; independent client render trees were deleted. Windows disable, Android enable/update, browser/native rereads, mobile history/details/wizard/composer and sign-in were observed on a common disposable Review fixture. Remaining live coverage: every archive/trash/recovery and auxiliary-page path, further column layouts, filter/label recovery on the consolidated build, notification item focus, activity, sharing, IME/system Back/resume, cross-client realtime and reference-exact dimensions/theme. Prior policy blocks were resolved after the owner enabled access; they are not a current blocker. UI 47%, Android 25%, Automation 58%, overall 22%. Older entries below are historical evidence and must not be read as missing shared renderers.

- **Status Edit labels remains incomplete; the owner's foundation task takes priority.** Source native reference app 0.1.5 saves valid recovered label patches automatically on editor mount; the corrected Rust implementation preserves this rule. In-session errors retain Retry. Text and Numbers keyboard Enter are observed through the Rust Android adapter; label fields still need their own fresh Enter check. System Back delivery, Android New label/Custom touch, OS Custom chooser and palette retention, untouched virtual-default ordering, failure copy and exact dimensions/focus remain open. The consolidated build needs the full recovery journey rerun; older label evidence remains in the workflow register. Columns 22% includes the narrow scalar milestones.

- **Views and filters:** retained title/Status/Blank/physical-group filters and named personal views are shared. Current-build browser save/reopen and mobile Apply/Discard/recovery need live checks. Active/default view persistence, shared editing, sorting/derived grouping, advanced expressions, Item chips, draft review/save-to-current-view and source popover placement remain missing. The earlier expired-host, clipboard-prompt and incompatible automation-consumer reports are historical, not current blockers. Views 13%.

- **Main table and navigation:** source-exact typography/density, global header/workspace picker, all configured column types, summaries, full source selection actions, native footer/navigation and every menu/keyboard path are incomplete. Search remains name-only without source tags/paging. Shared Text panning was observed on 673px Windows/Chrome and 360px Android; other column layouts and full source composition remain incomplete. Text focus-loss save and keyboard Enter were observed on Android; other editors, graphical conflict/offline recovery and Back/resume need observation. Earlier browser Status absence and separate mobile renderer reports are superseded by the shared implementation.

- **Auxiliary journeys:** archive/trash/descendant recovery, notification exact-item opening, activity, sharing, directory search, permission loss and realtime reconnect/catch-up need current-build cross-platform observations. Browser activity/notification forwarding passes the protected host test; source sharing and tests do not close these visible journeys. Conversations, item/update composer, team/account management and other unported column types remain outside the already-built UI.

- **Reference comparison:** native reference app comparison is available and was used for Status-label behavior. This consolidation verified connected Rust journeys across the three clients; it did not repeat every source comparison. Keep the reference native app in its separate emulator for same-fixture, same-size touch/IME/Back/resume checks. No complete workflow/UI/UX parity claim is warranted. UI 47%, Android 25%; older screen-only Main table estimates were not reassessed.

## Workflow parity

- One shared source does not make unfinished operations complete. Continue one shared screen at a time, connect every platform in the same change, and keep all three running together.
- Keep existing session/origin/Keystore and permission behavior in adapters; product drafts, pending guards, errors and recovery belong to the shared screen.

## Verification

- Computer Use drives Chrome only. It refuses Firefox with *"browser URL policy enforcement is not yet supported"*, so Firefox checks stay manual.
- GPUI windows expose a weak accessibility tree; some controls must be verified by screenshot and pointer position rather than element names.
- There is no custom browser driver, OCR, accessibility mirror or DOM mirror, and none will be added.

## Delivery

- No signed Windows installer or Android build is part of the current target. The app runs from `cargo`.
- The local database helper assumes the disposable `rustday_test` cluster for tests; ordinary runs use the development database.

## Automation

- Manage, history, wizard and notification composer now render through one shared implementation on all three clients. Browser create/save and connected native/mobile rule read/toggle/update were observed; Android history was empty.
- Engine/replay/migration and protected host-route tests remain the operation evidence. A connected Android event-to-run/inbox journey, populated history details and live failure/retry still need observation on the consolidated build.
- Button-click, conversation/mention/reaction triggers, people/date actions and dependency tracking remain unported because the corresponding board features are absent. Full source visual/interaction parity is not claimed.
