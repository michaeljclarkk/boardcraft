# boardcraft

boardcraft is the native Rust port of an tool I made for my jobs' internal workflows: its entire C# and React/TSX surface rebuilt in Rust with Longbridge GPUI Kit and PostgreSQL. The whole product is the scope.

**The only job is to get boardcraft running 1:1 with the internal tool, in Rust only. Write Rust code, run it, and test the UI with Computer Use and GPUI Kit tests. No extra harnesses or infrastructure.**

**Parity includes workflow, UI and UX.** Match the result and the experience of reaching it: layout and density, controls and labels, defaults, feedback, keyboard/touch, focus and dismissal, navigation, failure/retry, and preserved selection and drafts. A screen is complete only after comparison in the running apps; tests or screenshots alone do not close it. Remaining differences are recorded in [the workflow register](docs/workflows.md).

Delivery shape: two containers — `boardcraft` on **5078** for every client, and the database private behind it. Documented in [docs/deployment.md](docs/deployment.md); not built yet.

Everything here is our own work: our schema, our rules, our controls, our names and our fixtures. This repository contains no other product's code, assets or wording. See [AGENTS.md](AGENTS.md) for the rule that applies to every change.

<!-- PORT-STATUS:START -->
## Port map

**Overall: 61%** — mean across 16 areas. A handoff names one area; it includes its Rust rules, UI and desktop/browser/Android behaviour. Once the contract is stable, UI and cross-platform work run as two concurrent subagents.

| Area | What it covers | Code home | Ported |
|---|---|---|---|
| [Foundation: database and store](areas/foundation.md) | Schema, migrations, board/group/item persistence, transactions and failure recovery. Everything else depends on these rules being correct and durable. | `crates/board/src/store`, `crates/board/migrations` | 100% |
| [Accounts and access](areas/accounts.md) | Sign-in, sessions, roles, workspace and board visibility, and permissions. A board action is allowed only when the owning rule says so. | `crates/account/src`, `crates/mobile-edit-host/src/access.rs`, `crates/boardcraft-ui/src/login.rs`, `crates/desktop/src/connected.rs`, `crates/web/src/shell.rs`, `android/src/login.rs` | 35% |
| [Teams and users](areas/teams.md) | Users, roles, teams and membership: create and manage accounts, assign roles, add people to teams and keep access rules consistent with board permissions. | `crates/account/src/users`, `crates/account/src/teams` | 5% |
| [Boards, groups and items](areas/boards.md) | The board list, groups, items, rename, ordering, selection, move, archive and trash, across desktop, browser and Android. | `crates/board/src`, `crates/boardcraft-ui/src/workspace.rs`, `crates/boardcraft-ui/src/navigation.rs`, `crates/boardcraft-ui/src/groups.rs`, `crates/boardcraft-ui/src/groups`, `crates/boardcraft-ui/src/board_view.rs` | 100% |
| [Columns and cells](areas/columns.md) | Every column type: setup, defaults, validation, editors, display, formulas, linked items and file cells. The same rule serves direct edits, batch writes and imports. | `crates/board/src/columns`, `crates/board/src/store/columns.rs`, `crates/board/src/store/files.rs`, `crates/board/src/store/connections.rs`, `crates/mobile-edit-host/src/columns.rs`, `crates/mobile-edit-host/src/column_cells.rs`, `crates/mobile-edit-host/src/files.rs`, `crates/mobile-edit-host/src/connections.rs`, `crates/mobile-edit-host/src/web_session.rs`, `crates/mobile-edit-client/src/status.rs`, `crates/mobile-edit-client/src/columns.rs`, `crates/mobile-edit-client/src/files.rs`, `crates/mobile-edit-client/src/connections.rs`, `crates/boardcraft-ui/src/status_labels.rs`, `crates/boardcraft-ui/src/status_palette.rs`, `crates/boardcraft-ui/src/groups/status_column.rs`, `crates/boardcraft-ui/src/groups/status_column`, `crates/boardcraft-ui/src/groups/columns.rs`, `crates/boardcraft-ui/src/groups/text_cell.rs`, `crates/boardcraft-ui/src/groups/files.rs`, `crates/boardcraft-ui/src/groups/connections.rs`, `crates/boardcraft-ui/src/groups/connections` | 100% |
| [Views and charts](areas/views.md) | Saved views, filters, sorting, grouping, chart settings and forms. Shared and personal settings stay distinct. | `crates/board/src/views.rs`, `crates/boardcraft-ui/src/groups/views.rs`, `crates/boardcraft-ui/src/groups/map.rs`, `crates/boardcraft-ui/src/session.rs` | 100% |
| [Automation engine](areas/automation.md) | Triggers, conditions, actions, scheduling and retries. Port the rule engine, its editor UI and its desktop/browser/Android behaviour together. | `crates/board/src/automation`, `crates/boardcraft-ui/src/automation.rs`, `crates/boardcraft-ui/src/automation` | 58% |
| [Notifications](areas/notifications.md) | Inbox, preferences, seen state and email/push delivery. A notification points at the record and action that produced it. | `crates/board/src/notifications.rs`, `crates/mobile-edit-host/src/notifications.rs`, `crates/mobile-edit-client/src/notifications.rs`, `crates/boardcraft-ui/src/inbox.rs`, `crates/boardcraft-ui/src/workspace.rs` | 15% |
| [History and activity](areas/history.md) | Activity log, updates, revisions and undo. History is append-only and survives restart. | `crates/board/src/history`, `crates/mobile-edit-host/src/activity.rs`, `crates/mobile-edit-client/src/activity.rs`, `crates/boardcraft-ui/src/activity.rs`, `crates/boardcraft-ui/src/workspace.rs` | 10% |
| [Realtime](areas/realtime.md) | Live board refresh and presence: the SignalR equivalent. A second client sees an accepted change without a manual reload. | `crates/mobile-edit-host/src/realtime.rs`, `crates/mobile-edit-client/src/realtime.rs`, `crates/boardcraft-ui/src/groups.rs`, `crates/desktop/src/connected.rs`, `android/src/realtime.rs`, `crates/web/src/session.rs` | 100% |
| [Durable jobs](areas/jobs.md) | Background scheduling that survives restart: the Hangfire equivalent. Enqueue only after the owning transaction commits, and make retries safe. | `crates/jobs` | 100% |
| [UI components](areas/ui.md) | GPUI Kit controls, layout, theme, dialogs, keyboard and focus. The entire shared application UI lives in `boardcraft-ui`: screens, composition, retained drafts, controls and platform presentation conditions. Windows and browser present the reference app's desktop layout; Android presents the reference mobile app's phone screens from the same components. 2026-12-15 — **53% → 54%.** Shared table Updates bubbles now carry a theme-aware numeric badge when the root update count is positive and expose the `N updates` description while keeping the existing tooltip, focus/disabled states and click route. The changes live in the shared Rust UI and were observed in Chrome, Windows and Android; focused desktop/mobile GPUI tests pass. [Evidence](../docs/workflows.md#2026-12-15--row-update-count-badges). 2026-12-14 checkpoint: **52 →53%** for the observed shared CSV/TSV, lossless JSON and inert Markdown preview displays, native presentation conditions and linked-entry outline/routing corrections. Windows, browser and the dedicated Pixel run the same FilesCell. Rendered CSV/Markdown selection and actual browser Copy remain gaps; no completed-preview claim. The Owner requested commit/push and a stop here. [Verification and limits](../docs/workflows.md#2026-12-14--native-text-reference-and-pixel-responsiveness-checkpoint). | `crates/boardcraft-ui`, `crates/desktop/src`, `crates/web/src`, `android/src` | 54% |
| [Files and conversations](areas/files.md) | Attachments, previews, comments and chat. Files are stored once, previewed safely and reachable from the record they belong to. | `crates/boardcraft-ui/src/groups/files.rs`, `crates/boardcraft-ui/src/groups/files`, `crates/boardcraft-ui/src/groups.rs`, `crates/boardcraft-ui/src/groups/map.rs`, `crates/boardcraft-ui/src/groups/map/kanban.rs`, `crates/boardcraft-ui/src/media.rs`, `crates/boardcraft-ui/src/item.rs`, `crates/boardcraft-ui/src/item/activity.rs`, `crates/boardcraft-ui/src/item/updates.rs`, `crates/boardcraft-ui/src/item/updates`, `crates/boardcraft-ui/assets/fonts`, `crates/boardcraft-ui/src/workspace.rs`, `crates/boardcraft-ui/src/workspace/chats.rs`, `crates/boardcraft-ui/src/workspace/desktop.rs`, `crates/boardcraft-ui/src/navigation.rs`, `crates/boardcraft-ui/src/tab_bar.rs`, `crates/boardcraft-ui/src/workspace/tests.rs`, `crates/boardcraft-ui/src/session.rs`, `crates/boardcraft-ui/src/session/native.rs`, `crates/board/src/store/files.rs`, `crates/board/src/store/conversations.rs`, `crates/board/src/store/conversations`, `crates/board/src/store.rs`, `crates/board/src/automation.rs`, `crates/board/src/automation/engine.rs`, `crates/board/migrations`, `crates/mobile-edit-host/src/files.rs`, `crates/mobile-edit-host/src/conversations.rs`, `crates/mobile-edit-host/src/activity.rs`, `crates/mobile-edit-host/src/graphql.rs`, `crates/mobile-edit-host/src/graphql_types.rs`, `crates/mobile-edit-host/src/access.rs`, `crates/mobile-edit-host/migrations/0014_workspace_chats.sql`, `crates/mobile-edit-client/src/files.rs`, `crates/mobile-edit-client/src/conversations.rs`, `crates/mobile-edit-client/src/activity.rs`, `crates/mobile-edit-client/src/gql.rs`, `crates/web/src/board_transport.rs`, `crates/web/src/binding.rs`, `crates/web/src/startup.rs`, `crates/web/src/file_picker.rs`, `crates/web/src/shell.rs`, `crates/desktop/src/main.rs`, `crates/desktop/src/connected.rs`, `android/Cargo.toml`, `android/src/lib.rs`, `android/src/clipboard.rs`, `android/src/file_picker.rs`, `crates/boardcraft-ui/assets/files_empty.svg`, `crates/mobile-edit-host/src/lib.rs`, `crates/mobile-edit-host/src/web_assets.rs`, `Cargo.toml`, `Cargo.lock`, `android/Cargo.lock`, `tools/src/web_platform.rs`, `tools/patches/gpui-pre-wgpu.patch`, `tools/patches/cosmic-text.patch`, `android/AndroidManifest.xml`, `android/res/xml/boardcraft_file_paths.xml`, `android/res/raw/noto_color_emoji_license.txt`, `android/src/file_opener.rs`, `tools/android/src/package.rs` | 91% |
| [Import and export](areas/import.md) | Spreadsheet and archive import, mapping, progress, cancellation, retry and publication. Reject bad input without exposing partial results. | `crates/board/src/import`, `crates/desktop/src/import` | 25% |
| [Search](areas/search.md) | Board, workspace and global search. Results respect access and return the record, not just a label. | `crates/boardcraft-ui/src/board_search.rs`, `crates/boardcraft-ui/src/global_search.rs`, `crates/boardcraft-ui/src/global_search`, `crates/boardcraft-ui/src/navigation.rs`, `crates/mobile-edit-host/src/global_search`, `crates/mobile-edit-client/src/global_search.rs` | 45% |
| [Android](areas/android.md) | the reference mobile app's phone screens: native Home (Rise and shine), Chats (Pal), My Work, Notifications and the item screen; the board keeps the reference app's board content with a native top bar and dock; More is deprecated into App Settings. Each screen is built once in the shared UI and presented only on mobile. Boardcraft's Android target is only the dedicated Pixel 10 AVD `Reference_Test_Pixel_16G` at `emulator-5556`; the old `Rustday_Edit_X64` emulator and every other device are not boardcraft targets. 2026-12-15 — **44% → 45%.** The rebuilt signed APK on the available Pixel 10 AVD (`Tuesday_Test_Pixel_16G`, emulator-5556) shows the shared table's numeric Updates bubbles in the phone Software Development board (2, 2, 8, 1, 3, 1 and no badge on the zero-update row). Native CSV preview and a cross-cell highlight were also observed, but Android clipboard readback and rendered Markdown selection remain unverified. [Row-badge evidence](../docs/workflows.md#2026-12-15--row-update-count-badges). 2026-12-14 checkpoint: **42 →44%** for the dedicated Pixel's observed shared native Files viewer: CSV/Raw, JSON/Raw, Markdown/Raw, malformed fallbacks, real variable bold/italic, emoji, safe Close and the previously verified image/text external opening. The reference app's actual native viewer now supplies same-fixture reference observations. The Owner confirms emulator usability after restarting the same AVD/data. Database/media previews, rendered-text selection and the wider phone workflows remain incomplete. The Owner requested commit/push and a stop here. [Verification and limits](../docs/workflows.md#2026-12-14--native-text-reference-and-pixel-responsiveness-checkpoint). | `crates/boardcraft-ui/src`, `android/src` | 45% |

![Port status](docs/port-status.svg)

**How the percentage works.** 0% is not started. 100% means every workflow in that area matches the internal tool on desktop, browser and Android — behaviour and UI, observed in the running app. Count verified user-visible behaviour only, never code, tests or scaffolding. When unsure, lower it. Change an area's `percent` in `areas/<id>.md`; the table and chart regenerate on commit.
<!-- PORT-STATUS:END -->

**First workflow:** Two items on a board are both called “Review”. Rename the second one to “Review artwork”, close the app, then reopen the board. The first row should still say “Review”; the second should keep its new name. The edit targets the item's ID, so matching titles never decide which row changes.

**Available today:** The [board integration test](crates/board/tests/board_edit.rs) verifies the rename in memory. The [PostgreSQL test](crates/board/tests/postgres_board.rs) checks persisted results after reconnecting. [Shared Workspace tests](crates/boardcraft-ui/src/workspace/tests.rs) cover navigation, pending edits, focus and recoverable auxiliary reads; every client mounts that same implementation. The legacy desktop-only renderer and its tests are retired. Follow the [persistent development loop](docs/development.md#persistent-application-development-loop). The [workflow register](docs/workflows.md) tracks what is verified and what is still open.

Windows is the active desktop target; Android runs only on its dedicated Pixel 10 emulator (`Reference_Test_Pixel_16G`, `emulator-5556`), never the old `Rustday_Edit_X64` or any other device. iOS follows Android, once Android's checks pass and a Mac is available. Rust owns the rules for board operations, PostgreSQL stores saved board data, and [Longbridge GPUI Kit](https://github.com/longbridge/gpui-kit) supplies the desktop controls.

## Open a board in the browser

The normal development loop uses the persistent application server, not the disposable viewer. From the checkout root on Windows, with the existing database URL in `RUSTDAY_DATABASE_URL`:

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- dev -- cargo build --locked -p boardcraft-mobile-edit-host
# Build the current web bundle first; see docs/development.md.
cargo run --locked -p boardcraft-mobile-edit-host -- serve --database $env:RUSTDAY_DATABASE_URL --bind 127.0.0.1:5085 --web crates/web/dist
```

Open **http://127.0.0.1:5085/** and sign in using the development identity configured in ignored `.env` (`admin` / `admin` locally). The server reuses the existing Review board and database after restart. Windows and Android connect to that same listener and mount the same Rust Workspace. See the [persistent development loop](docs/development.md#persistent-application-development-loop) for build, launch and Android commands. The passwordless disposable-viewer client path is retired; it is not the full-app acceptance path.

## Requirements

Install Rust with Cargo, rustfmt and clippy. Desktop work adds Visual Studio's **Desktop development with C++** workload, the Windows SDK, CMake and a graphical session. Local app runs default to a persistent pgrust0.3 development database; tests use isolated schemas in their dedicated test database. Cargo build scripts and tests run with your account's permissions, so use a checkout and development account that hold no production credentials. A fresh public checkout must build without private material; the [development runbook](docs/development.md) names the tools and environment variables.

## Developer commands

Work directly from the checkout: pick the current delivery step, build it, run it, and report what you saw. The tools binary only prepares, builds and runs:

```sh
cargo run --locked --manifest-path tools/Cargo.toml -- dev -- cargo build --locked -p boardcraft-desktop
cargo run --locked --manifest-path tools/Cargo.toml -- postgres start|stop|exec -- PROGRAM [ARG...]
cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web
cargo run --locked -p boardcraft-mobile-edit-host -- serve --database $env:RUSTDAY_DATABASE_URL --bind 127.0.0.1:5085 --web crates/web/dist
```

The queue runner and unattended dispatch were removed. Do not rebuild them.

Use Computer Use for live UI observations and GPUI Kit tests for control behavior. The former browser and Android UI drivers are historical; do not rebuild them.

## Where to read next

| Question | Read |
|---|---|
| What do I build next, and what counts as done? | [ROADMAP.md](ROADMAP.md#delivery-order-owner-direction-2026-11-28) and [docs/workflows.md](docs/workflows.md) |
| How do I build, run and recover the environment? | [docs/development.md](docs/development.md) |
| Where does behaviour live? | [docs/architecture.md](docs/architecture.md) |
| What is verified, and what is still unknown? | [docs/workflows.md](docs/workflows.md) |
| Which document do I update for this change? | [docs/README.md](docs/README.md) |
| How must a worker behave? | [AGENTS.md](AGENTS.md) |
