# Roadmap and next task

Updated 2026-11-29. This file holds the one task to work on next. The delivery order lives in [ROADMAP.md](../ROADMAP.md#delivery-order-owner-direction-2026-11-28); the dated history lives in its [progress log](../ROADMAP.md#progress-log).

**Only job:** a 1:1 Rust port of the whole product's C# and React/TSX surface. Write code, run it, test the UI with Computer Use and GPUI Kit tests. No harnesses, orchestrators, packets or new infrastructure.

## Next task

**Owner correction completed, 2026-11-29: one shared application UI.** Existing screens and state now live in `boardcraft-ui`; Windows, browser and Android use them with explicit mobile presentation and OS/transport adapters. Old platform render trees were removed. All three ran concurrently on the same Review fixture: shared sign-in/table/automation and cross-client rule revisions were observed, including mobile wizard/composer/update. See [current evidence](workflows.md) and [remaining parity gaps](gaps.md). Future screens must land shared on every platform in the same change.

**Columns — finish the remaining Status Edit labels parity gaps.** Signed-in reference Android app 0.1.5 now runs against localhost:5078 using the existing local admin session. Its native comparison proved that valid retained label drafts automatically save when Edit labels reopens; the previous strict recovered-draft Retry gate was a porting mistake and has been corrected and verified across Rust clients. Keep this label-metadata rule distinct from deliberate retry for failed bulk cell writes. The source also confirmed New label focus, Custom colour selection and Enter hiding the keyboard. Rust keyboard dismissal, native Back routing, virtual-default ordering, the Kit Custom chooser/palette dismissal difference and exact native dimensions remain open. Continue this same screen before selecting another. Continue through the shared implementation; the consolidated builds now include automation, and all platforms must remain running together.

Current area estimates: Columns 17%, UI 47%, Android 25%, Automation 58%; generated overall 21%. Older scoped Main table estimates (Windows 45%, Android 38%) describe earlier observations and were not reassessed as whole-client figures. Native label evidence and debug-stack workarounds are recorded in the workflow register.

Acceptance:

- **Workflow, UI and UX parity are all required.** Match the same journey, defaults, action order, feedback, keyboard/touch interactions, focus, dismissal, loading, failure/retry and draft preservation. A working operation or a similar screenshot alone does not close a screen. Verify these in the running clients against the reference and record any remaining difference.
- The same fixture shows the same boards in the same order.
- Opening a board shows the same table, groups, controls and labels as the internal tool at the same window size.
- Rename works with double-click and F2; Escape cancels; Enter or focus loss saves.
- The saved value survives closing and reopening the app.
- Failure states (validation, unavailable, conflict, retry) look and behave like the internal tool.
- Any remaining difference is written in [workflows.md](workflows.md), not left in chat.
- No harness, driver, orchestrator, packet runner, new crate, dependency, abstraction or infrastructure is added. The change is the screen only.

Finish this shared board journey and record the observed result. The owner has authorized the same UI on Android in parallel; unrelated group management, auth and infrastructure remain outside this slice.

## Recently delivered

- **2026-11-28 — Agent setup reset.** Product-first `AGENTS.md`, workflow + UI parity as equal criteria, 100% Rust restated, coordinator/packet gates removed, queue runner removed, custom UI harnesses retired, delivery order resliced. No application code changed. Details in the [progress log](../ROADMAP.md#progress-log).

## Open gaps

[gaps.md](gaps.md) is the current list. Read it before choosing work.
