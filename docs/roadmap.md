# Roadmap and next task

Updated 2026-11-29. This file holds the one task to work on next. The delivery order lives in [ROADMAP.md](../ROADMAP.md#delivery-order-owner-direction-2026-11-28); the dated history lives in its [progress log](../ROADMAP.md#progress-log).

**Only job:** a 1:1 Rust port of the whole product's C# and React/TSX surface. Write code, run it, test the UI with Computer Use and GPUI Kit tests. No harnesses, orchestrators, packets or new infrastructure.

## Next task

**Owner correction completed, 2026-11-29: one shared application UI.** Existing screens and state now live in `boardcraft-ui`; Windows, browser and Android use them with explicit mobile presentation and OS/transport adapters. Old platform render trees were removed. All three ran concurrently on the same Review fixture: shared sign-in/table/automation and cross-client rule revisions were observed, including mobile wizard/composer/update. See [current evidence](workflows.md) and [remaining parity gaps](gaps.md). Future screens must land shared on every platform in the same change.

**Foundation — database and store to verified 100%, at The Owner's direction on 2026-11-29.** The owner explicitly expanded this session to the foundation area, replacing the previous next-screen priority. Status revisions/transactions and the shared Text-column journey are verified across Windows/browser/Android. Text definitions/cells preserve metadata, whitespace, history and retained recovery; that milestone reached 50%. The latest Numbers milestone below extends the work, with no claim of complete foundation parity.

**Numbers store milestone verified, 2026-11-29; foundation is 52%, not complete.** One typed numeric store and the existing shared editor now support exact decimal values, null clears, shared item revisions, atomic history/effects, retained Number drafts and exact filtered group sums. Windows created/saved 1.2300, Chrome validated/saved -2.25/cleared, Android Enter saved 12.50, and all clients reread total 10.25. Final builds reopened a copied review fixture; the corrected 240px validation panel was observed in Chrome and Numbers activity 4/3/2 on Android.

**Numbers rejection/recovery milestone verified, 2026-11-29; foundation is 53%, not complete.** Windows, Chrome and Android showed the precise rounding warning, deliberately retried and dismissed it on common viewer 52342. Accepted 12.50/-2.25/total 10.25, revisions/stamps and empty Numbers history stayed unchanged. Shared warnings remain reachable after pan; explicit Mobile insets now match source 16px/0px. The source's 68px tail remains, and complete short values/totals are reachable at an intermediate touch pan position. The source inline banner wrapping and live intermittent frozen-name/checkbox paint remain gaps. Native reference app cannot load its saved server, including after Retry. The Owner chose **Keep the keyboard gap recorded**; do not change compatibility tooling/backend/checksums for that gap.

**Numbers scale-only persistence verified, 2026-11-29; foundation is 54%, not complete.** The accepted spelling advances the item revision/stamp and drives automation conditions/cascades; numeric equality preserves the durable cell row/scale/clock and creates no Numbers history. Ordinary reads replace the accepted-scale ACK, retaining independent fresh drafts. Windows, Chrome and Android each submitted 12.500 on viewer 63278 and settled at stored 12.50; SQL confirmed successive revisions 5/6/7 and an untouched cell row. Android Activity showed zero changes. Full Numbers UI/recovery and native-reference gaps remain recorded.

**Checkbox and first-created scalar history verified, 2026-11-29; foundation is 56%, not complete.** Shared Checkbox/160 creation and strict Boolean/null saves preserve the existing typed store and item revision. First-created scalar cells capture two default-array activity entries plus a changed value. Common viewer 63449 ran Windows check (5), Chrome uncheck (6), Android check (7), Chrome explicit Retry uncheck (8) and final Android Retry check (9). All three observed rejected choices without durable changes; Chrome retained failure across reload and Dismiss removed it. Android's final icon adapter shows the tick, no keyboard and seven activity entries. Final Windows/Chrome rereads matched; SQL confirmed revision/stamp/history and preserved Text/Status/Numbers/total 10.25.

**Precise retained-cell reasons verified, 2026-11-29; foundation is 57%, not complete.** Windows cold-reopened its exact Number rounding rejection, including independent fresh validation/Escape/Dismiss. Chrome retained its exact connection reason across reconnect/reload and Dismissed without a save. Android retained the same reason across reconnect/app-only cold restart; SQL stayed at 4/2 with zero activity until explicit Retry unchecked at 5, with one Activity entry and no keyboard. Windows/Chrome rereads matched; other cells/total 10.25 stayed intact. Legacy/unknown journals and independent failure reasons pass 17 focused shared checks. The Owner positioned the Android Checkbox after fast automated drags repeatedly flung past it; no scrolling physics or tooling changed.

**Separate Retry-read warnings verified, 2026-11-29; foundation is 58%, not complete.** On final common viewer 51368, Windows/Chrome showed a separate 41px alert with 12px gap above unchanged original failures after a read timeout. Android showed the exact connection alert wrapped to 56px above its retained Ink failure; reconnecting sent no write and explicit Retry saved one True→False change at 4. Chrome explicit Retry checked Sketch at 5. Dismiss/success/reload keep the alert; a new visit clears it. Final cross-client rereads/SQL agreed, with five activity rows and intact other cells/total 10.25. Shared TextCell19, final geometry1 and all three builds passed. The Owner positioned Android's Checkbox; the returned Ink check/rejected uncheck became the documented test baseline. Source raw non-network read messages and global connection modal/offline feedback remain open.

**Next action: Date storage and its shared editor.** Port the dynamic Date column's date and optional whole-second Brisbane time, paired draft/validation, Apply/Clear value/Cancel, retained close/reopen behavior, accepted range summary and atomic history/effects through the existing shared cell owner and typed store. Compare the actual dynamic Date screen before freezing the contract; the legacy Due/Completed editor is a different mapped field. Continue other typed cells, complete column lifecycle/settings and imported/system identity, atomic multi-column saves, imports/provenance/checkpoints, broader history and derived/relationship storage until foundation is actually verified complete. The owner chose to keep the decimal-keyboard gap recorded; do not reopen that tooling exception.

Status Edit labels still needs its own current-build IME/Back, default ordering, Custom chooser and dimensions checks. Text Enter now saves and dismisses the Android keyboard through the existing Rust IME patch. Compact name geometry and scroll overshoot/changed-extent recovery were corrected and tested; full source activity, dialog centering, table chrome/density, toolbar/group-heading panning, realtime delivery and native reference Text/rotation observations remain open. Keep Windows, Chrome, Android and the reference running together.

Current area estimates: Foundation 58%, Columns 28%, UI 48%, Android 26%, Automation 58%; other area estimates are unchanged. The generated port map is current; older scoped Main table estimates (Windows 45%, Android 38%) describe earlier observations and were not reassessed as whole-client figures. Native evidence and debug-stack workarounds are recorded in the workflow register.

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
