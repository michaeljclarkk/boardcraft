# Roadmap and next task

Updated 2026-11-29. This file holds the one task to work on next. The delivery order lives in [ROADMAP.md](../ROADMAP.md#delivery-order-owner-direction-2026-11-28); the dated history lives in its [progress log](../ROADMAP.md#progress-log).

**Only job:** a 1:1 Rust port of the whole product's C# and React/TSX surface. Write code, run it, test the UI with Computer Use and GPUI Kit tests. No harnesses, orchestrators, packets or new infrastructure.

## Next task

**Owner correction completed, 2026-11-29: one shared application UI.** Existing screens and state now live in `boardcraft-ui`; Windows, browser and Android use them with explicit mobile presentation and OS/transport adapters. Old platform render trees were removed. All three ran concurrently on the same Review fixture: shared sign-in/table/automation and cross-client rule revisions were observed, including mobile wizard/composer/update. See [current evidence](workflows.md) and [remaining parity gaps](gaps.md). Future screens must land shared on every platform in the same change.

**Foundation — database and store to verified 100%, at The Owner's direction on 2026-11-29.** The owner explicitly expanded this session to the foundation area, replacing the previous next-screen priority. Status revisions/transactions and the shared Text-column journey are verified across Windows/browser/Android. Text definitions and cells extend the existing store, preserve metadata and history, and support typed clears, validation, retained drafts and deliberate recovery. The final common fixture observed native revision 2, browser clear 3, Android keyboard Enter save 4, activity 4/3/2 and native/browser rereads. Foundation is now 50%; this is a partial milestone, not completion.

**Next action: add a Numbers column, edit/clear its cell, and reopen it durably.** Follow the reference app's numeric validation, formatting and save/clear/recovery behavior. Extend the one definition/cell store and shared `boardcraft-ui` editor, then connect Windows/browser/Android concurrently using transport/OS adapters. Preserve existing Status/Text identities, values, shared revisions and activity through schema changes. Continue through the remaining typed cells, complete column lifecycle/settings and imported/system identity, atomic multi-column saves, imports/provenance/checkpoints, broader history and derived/relationship storage until foundation is actually verified complete.

Status Edit labels still needs its own current-build IME/Back, default ordering, Custom chooser and dimensions checks. Text Enter now saves and dismisses the Android keyboard through the existing Rust IME patch. Compact name geometry and scroll overshoot/changed-extent recovery were corrected and tested; full source activity, dialog centering, table chrome/density, toolbar/group-heading panning, realtime delivery and native reference Text/rotation observations remain open. Keep Windows, Chrome, Android and the reference running together.

Current area estimates: Foundation 50%, Columns 20%, UI 47%, Android 25%, Automation 58%; generated overall remains 21%. Older scoped Main table estimates (Windows 45%, Android 38%) describe earlier observations and were not reassessed as whole-client figures. Native evidence and debug-stack workarounds are recorded in the workflow register.

Acceptance:

- **Workflow, UI and UX parity are all required.** Match the same journey, defaults, action order, feedback, keyboard/touch interactions, focus, dismissal, loading, failure/retry and draft preservation. A working operation or a similar screenshot alone does not close a screen. Verify these in the running clients against the reference and record any remaining difference.
- The same fixture shows the same boards in the same order.
- Opening a board shows the same table, groups, controls and labels as the internal tool at the same window size.
- Rename works with double-click and F2; Escape cancels; Enter or focus loss saves.
- The saved value survives closing and reopening the app.
- Failure states (validation, unavailable, conflict, retry) look and behave like the internal tool.
- Any remaining difference is written in [workflows.md](workflows.md), not left in chat.
- No harness, driver, orchestrator, packet runner, new crate, dependency, abstraction or infrastructure is added. The change is the screen only.

Finish each shared foundation journey and record the observed result before the next. The owner requested the whole foundation area to completion, with GPT-6.1 Sol xhigh UI and cross-platform subagents working concurrently. Unrelated auth and infrastructure remain outside the task.

## Recently delivered

- **2026-11-28 — Agent setup reset.** Product-first `AGENTS.md`, workflow + UI parity as equal criteria, 100% Rust restated, coordinator/packet gates removed, queue runner removed, custom UI harnesses retired, delivery order resliced. No application code changed. Details in the [progress log](../ROADMAP.md#progress-log).

## Open gaps

[gaps.md](gaps.md) is the current list. Read it before choosing work.
