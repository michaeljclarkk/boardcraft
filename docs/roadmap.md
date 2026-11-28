# Roadmap and next task

Updated 2026-11-28. This file holds the one task to work on next. The delivery order lives in [ROADMAP.md](../ROADMAP.md#delivery-order-owner-direction-2026-11-28); the dated history lives in its [progress log](../ROADMAP.md#progress-log).

**Only job:** a 1:1 Rust port of the whole product's C# and React/TSX surface. Write code, run it, test the UI with Computer Use and GPUI Kit tests. No harnesses, orchestrators, packets or new infrastructure.

## Next task

**Columns — finish the remaining Status Edit labels parity gaps.** Windows save/restart/failed-draft Retry/focus and Android touch name/color/Home-resume are now observed, with browser cross-client reads. A discovered recovered-journal replay was fixed in all three clients; final live checks showed no save after reopen until deliberate Retry. Android's odd palette row was corrected and observed. Continue this same screen's Android Back/soft-keyboard Enter, New label/Custom and signed-in native reference comparison before selecting another screen. The original reference Android app app is open at the live service's login screen after normal Change server recovery. Windows exact-size comparison and the Kit Custom chooser/palette dismissal difference remain open. Preserve the separate automation-engine work; this slice did not rerun its combined integration.

Current estimates: Columns17%, UI43%; scoped native Main table Windows45%, Android38%. The generated overall estimate is20% including separately delivered automation work. Native label evidence and debug-stack workarounds are recorded in the workflow register.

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
