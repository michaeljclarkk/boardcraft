# Workflow verification register

This document records how Boardcraft workflows are verified and which platform limits remain. It is not a development-history log; Git history preserves earlier checkpoints.

## Verification standard

- **Shared rules and controls:** focused Rust tests in the owning crate. Controls use GPUI Kit test support; database rules use a disposable `boardcraft_test` database.
- **Visible behaviour:** Computer Use on the running Windows client, the browser served by `boardcraft-server`, or the dedicated Android emulator/device. Observe the action, accepted result, failure and recovery.
- **Transport and access:** contract tests against the server and store, including independent database readback for committed writes.
- **Builds:** build the affected clients from the current working tree after the last edit. A compile check or passing test does not prove that a running client uses the new output.

Do not add a browser driver, OCR, DOM mirror, GUI automation framework or substitute view layer to verify a screen. Record any platform that could not be observed instead of inferring its result.

## Accepted product baseline

The Owner accepted the shared UI and Android scope at the 2026-12-19 checkpoint after live checks of sign-in, remembered server URL, LAN/emulator origin handling, Home, My Work, Notifications, App Settings, board, item, update composer, files and system Back. The exact shared implementation remains `crates/boardcraft-ui`; Windows, browser and Android mount it through their transport and presentation adapters.

The Owner-defined scope excludes Pal conversations/execution and account-wide Trash/Archive because those services are not implemented. Those exclusions and other limitations are listed in [gaps.md](gaps.md).

## Product workflows

| Workflow | Shared owner | Verification |
|---|---|---|
| Sign in, choose a Boardcraft server, remember it per device and restore a session | `login`, `session`, `android/src/session*`, `crates/web/src/session.rs` | GPUI Kit login/control tests; server session tests; live sign-in and cold relaunch on Windows, browser and Android. |
| Browse workspaces and boards; search, filter, sort and save views | `workspace`, `groups`, `global_search`, `views` | Focused shared tests, host/store checks and live interaction on available clients. |
| Create and edit typed item fields, statuses and labels | `groups/columns*`, `item`, board store | Focused rule/control tests, PostgreSQL tests and live saves with independent readback. |
| Manage items, groups, selection, archive, trash and recovery | `groups*`, board store | Focused shared tests, atomic store tests and live actions where the platform was observed. |
| Import spreadsheets and account exports; export board data | `workspace/item_import*`, `groups/files*`, board store | Workbook fixtures and transport tests; live imports/exports on observed clients. |
| Post updates, reply, react, mention people, attach and preview files | `item/updates*`, `groups/files*`, server conversations/files | Shared tests and server checks; live checks on the platforms named in the current checkpoint. |
| Receive notifications and Don't Miss updates | `inbox`, server notifications | Shared tests, database delivery checks and live inbox actions on observed clients. |
| Automation rules and runs | `automation`, server automation routes/store | Focused rule tests, database transactions and live editor/run checks. |
| Realtime changes across connected clients | server realtime hub, client feed, shared board apply | Server/client unit and contract tests; concurrent live edits across clients. |
| Build, package and launch each client | Desktop, web and Android shells; `tools/`, `tools/android/` | Formatting, locked builds, packaging verifier and Computer Use on the launched output. |

## Identity checks

Identity is verified by inspecting the built outputs and manifests, not by the source constants alone:

- The Windows build produces `boardcraft.exe` and embeds the Boardcraft icon.
- The server build produces `boardcraft-server.exe`; its usage, startup log and served browser title say Boardcraft.
- The browser bundle is served by `boardcraft-server` and its page title is `Boardcraft`.
- The Android manifest declares application ID `com.mjc.boardcraft`, version name `0.1.0`, version code `1`, label `Boardcraft` and native library `boardcraft_android`.
- The shared sign-in screen shows the Boardcraft beaver icon from the same app artwork beside the Boardcraft wordmark; it uses no third-party brand mark.
- Application storage, environment variables and migration metadata use Boardcraft names. The compatibility migration is exercised by database tests.

### Identity verification, 2026-12-19–20

- `cargo check --locked --workspace` and the final debug builds of `boardcraft-server` and `boardcraft-desktop` passed. The outputs are `target/debug/boardcraft-server.exe` and `target/debug/boardcraft.exe`; both carry version `0.1.0` in Windows file metadata. The Windows client launched with the window title `Boardcraft`.
- The rebuilt browser bundle was served by the final `boardcraft-server` build at `/web/`: HTTP 200, page title `Boardcraft`, application name `Boardcraft`. The server started with `Boardcraft server 0.1.0`.
- The final signed x86_64 APK has `package='com.mjc.boardcraft'`, `versionCode='1'`, `versionName='0.1.0'`, label `Boardcraft`, and `lib/x86_64/libboardcraft_android.so`. It was installed on the dedicated `emulator-5556`; the running foreground activity was `com.mjc.boardcraft/dev.gpui.mobile.GpuiInputActivity` and its sign-in screen showed the Boardcraft beaver icon and wordmark, `Boardcraft server URL`, and `http://127.0.0.1:5085`. Post-sign-in navigation was not re-exercised in this identity pass.
- The running persistent database was upgraded in place: `boardcraft_migrations` at version 91 and `boardcraft_jobs_migrations` at version 1 exist and the previous names are absent. The focused board and jobs compatibility tests passed, as did all 17 jobs tests.
- Focused checks passed: shared sign-in (`4`), item fields/tabs (`1`), desktop argument parsing (`2`), Android host tests (`4`), repository tools (`7`), Android tools (`9`), and the complete shared client suite except one pre-existing label-decoding expectation (`114 passed, 1 failed`). The complete board database suite has eight pre-existing stale-expectation failures (`58 passed`); they concern later schema columns and migration-count assertions, not the migration-name compatibility introduced here.

### Architecture verification, 2026-12-20

Owner decision: the Windows, browser and Android clients are accepted as validated in their
current states for the completed architecture migrations. This pass therefore did not spend new
live interaction checks on sign-in, boards, items, updates or mobile screens; the accepted
baseline above stands. The release server, Windows client, browser bundle and an x86_64 Android
debug package were rebuilt from the final working tree.

- `cargo build --locked --release -p boardcraft-server -p boardcraft-desktop` succeeded in 3m37s
  after stopping the verified older listener on 5085 (it held the server executable). The
  rebuilt server is running from `target/release/boardcraft-server.exe` on
  `http://127.0.0.1:5085` serving `crates/web/dist`; the rebuilt `target/release/boardcraft.exe`
  launched against it with window title `Boardcraft` and `Responding=True`, then was closed.
  This was a launch smoke check only; no new client workflow interaction was observed.
- `cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web` and `trunk build` (pinned
  nightly) succeeded in 2m36s. `GET /` returned 200 and referenced the fresh
  `boardcraft-web-b75c74f5fe08de2d_bg.wasm` and `boardcraft-web-511daaaca848265a.js`.
- `cargo check --locked --manifest-path android/Cargo.toml --target x86_64-linux-android --lib`
  passed (one existing jni deprecation warning), `prepare-mobile` succeeded, and
  `tools/android build-debug --output-apk .private/session4/boardcraft-x86_64-4.apk` built the
  signed x86_64 debug APK. It was not installed or launched: no device was attached at handoff
  and the arm64 APK was not built.
- `cargo fmt --all -- --check`, `cargo fmt --manifest-path android/Cargo.toml -- --check`,
  `cargo check --locked --workspace --all-targets`, and
  `cargo +nightly-2026-10-31 check --locked -p boardcraft-web --target wasm32-unknown-unknown`
  passed.
- Focused tests on the final tree: board database tests (`scheduled_updates` 7,
  `board_preferences` 3, `board_workspaces` 4, `board_ownership` 2, `development_seed` 3,
  `account_import_state` 11, `workspace_chat_and_post_seen` 2, `pal_undo_receipts` 2,
  `notifications_delivery` 5, `pal_state` 10, plus `postgres_board` `command_` 4 and
  `board_organization_` 2 = 55 passed); account `account_session` 2 + `personal_account` 13 +
  `directory_teams` 13 = 28 passed; shared
  client 60 passed; shared UI `session::` 18 and `notification_policy` 2 passed; desktop
  clipboard 3 and draft paths 2 passed; server focused integration 19 passed (scheduled
  updates, workspace chat, account import, item import, accounts/sharing, workspace lifecycle,
  team directory, My Work, home/search, browser/native login, Pal undo, typed text, status,
  browser session binding, workspace membership, board organization); server library
  `settings::tests` 4, `pal::tests` 4, `notification_delivery` 9 passed/1 ignored and
  `account_import` 1 passed.
- Workflows not observed live this pass: a cross-client comparison on one persistent board of
  rename/cell/status/move writes (stored item/revision, activity, automation effects and
  realtime refresh), Android installation/runtime and arm64 packaging. These gaps are covered
  by the Owner's stated acceptance of the current client states for the architecture slices,
  not by a new interaction observation.
- Existing baseline failures were not treated as regressions: the wide-row/migration-snapshot
  board tests, the `job_workers` recurring board-import fixture failure (the board-only schema
  lacks `accounts`; verified unrelated), the loopback status-save `LegacySettings` rejection,
  and the previous shared-UI baseline failures were not re-run as part of this pass.

## When recording a new verification

Record the date, the exact running builds, the action and visible result, the focused checks that ran, and any platform or state that remained unobserved. Keep current gaps in [gaps.md](gaps.md); do not append a chronological log here.
