# Workflow verification

## Verification standard

- **Shared rules and controls:** focused Rust tests in the owning crate. Controls use GPUI Kit test support; database rules use a disposable `boardcraft_test` database.
- **Visible behaviour** — Exercise the workflow on each supported client. Check the result, failure feedback and recovery in the running application.
- **Transport and access:** contract tests against the server and store, including independent database readback for committed writes.
- **Builds:** build the affected clients from the current working tree after the last edit. A compile check or passing test does not prove that a running client uses the new output.

## Platform coverage

Windows, browser and Android share the screens in `crates/boardcraft-ui`. Live Android checks
covered sign-in, saved server addresses, LAN and emulator connections, Home, My Work,
Notifications, App Settings, boards, items, updates, files and system Back.

The PostgreSQL first-install check opened all eight Welcome views in the browser. Kanban and Charts agreed on seven items. Map displayed seven locations. Windows, Chrome and the dedicated Android emulator reached the sign-in form. GPUI Kit tests covered the replacement password step on desktop and mobile. The live Android and Windows checks stopped at sign-in.

See [known gaps](gaps.md) for unsupported services and limits on verification.

## Product workflows

| Workflow | Shared owner | Verification |
|---|---|---|
| Install a fresh server and replace the temporary password | `Host::initialize`, `welcome`, `account`, shared `login` | Server integration tests cover failed credential delivery, retry, password replacement, owner recovery and archived boards. The Welcome board uses the ordinary catalog with 35 typed columns and eight views. |
| Sign in, choose a Boardcraft server, remember it per device and restore a session | `login`, `session`, `android/src/session*`, `crates/web/src/session.rs` | GPUI Kit login/control tests; server session tests; live sign-in and cold relaunch on Windows, browser and Android. |
| Browse workspaces and boards; search, filter, sort and save views | `workspace`, `groups`, `global_search`, `views` | Focused shared tests, host/store checks and live interaction on available clients. |
| Create and edit typed item fields, statuses and labels | `groups/columns*`, `item`, board store | Focused rule/control tests, PostgreSQL tests and live saves with independent readback. |
| Manage items, groups, selection, archive, trash and recovery | `groups*`, board store | Focused shared tests, atomic store tests and live actions where the platform was observed. |
| Import spreadsheets and account exports; export board data | `workspace/item_import*`, `groups/files*`, board store | Workbook fixtures and transport tests; live imports/exports on observed clients. |
| Post updates, reply, react, mention people, attach and preview files | `item/updates*`, `groups/files*`, server conversations/files | Shared control and server tests, plus live checks of the update composer and file previews. |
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

## Verification limits

Windows launch and browser asset delivery were checked after the architecture changes.
The x86_64 Android debug APK built successfully. That build was not installed or launched,
and arm64 packaging was not checked. Earlier Android observations apply to the earlier build.

The focused tests covered board transactions, account access, client state and server integrations.
Cross-client edits still need a live check on the same persistent board. Rename an item, edit a
cell, change a status and move an item. Check the stored values and revisions, activity history,
automation effects and realtime updates on all three clients.
