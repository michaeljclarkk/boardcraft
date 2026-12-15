# Local development

Run commands from the checkout root. On Windows use x64 MSVC Rust, Visual Studio's **Desktop development with C++** workload, a Windows SDK and CMake. Install Cargo via [rustup](https://rustup.rs/) and add `rustfmt` and `clippy`. Preparing the workspace uses Git, tar and (on a cache miss) curl. The local database defaults to pgrust; PostgreSQL client binaries remain necessary for the helper and dump/restore. See [browser viewer](#browser-viewer) for the web toolchain.

## Local pgrust database

The owner activated the local migration on 2026-12-14. The installed runtime is `malisper/pgrust:v0.3`, pinned to digest `sha256:38bdddef1b14dd2aeb989630f9e1a22793bc4704b5321b3c0cdf8c9ec80655f6`. It reports PostgreSQL 18.6 compatibility. The v0.4-beta image rejects the application's nested `FOR SHARE` permission query; it is not the selected runtime. No Windows pgrust binary was produced: the native build fails on Unix networking, file, clock and random APIs.

The existing `Boardcraft-Docker` WSL distribution runs container `boardcraft-pgrust`, with persistent volume `boardcraft-pgrust-data-v03` and loopback endpoint `127.0.0.1:55438`. Windows server and client remain native. In ignored `.private/dev.json`, retain `postgresBin` for client tools and configure `"databaseEngine": "pgrust"` and `"pgrustDistro": "Boardcraft-Docker"`. pgrust is the helper's default engine; it requires the configured, already-migrated container and never silently initializes a replacement PostgreSQL database. An explicit `"databaseEngine": "postgres"` selects the retained old cluster.

The historical `postgres start|stop|exec` helper commands now operate on the selected engine. `start` keeps a hidden attached WSL process alive, verifies pgrust and the unprivileged application login, and logs startup under `%LOCALAPPDATA%/Rustday/postgres-dev/pgrust.log`. `exec` supplies both application and test database environment variables without putting credentials in argv. It does not prepare web dependencies; use `dev` or `prepare-web` when building them. Ignored `.env` selects the same pgrust endpoint for direct server runs.

Both original databases and roles were logically migrated. Before application startup, all 50 user tables (78,522 rows), row-content checksums, sequences and large-object inventories matched. The original PostgreSQL 17 cluster remains intact at `%LOCALAPPDATA%/Rustday/postgres-dev/data`, port 55437, and is stopped. Private migration dumps remain in `.private/pgrust-migration`; do not commit them. [Validation and limits](workflows.md#2026-12-14--owner-directed-local-pgrust-migration).

## Persistent application development loop

Use one persistent database and one application listener for Windows, Chrome and Android. Do not use `viewer`, a random schema, or a freshly seeded board for this loop. Existing local Review is `9556925d-ab54-4ad5-b093-a1356a437836`; use the UUID printed by your server, not a new seed command.

Verify the full product with all implemented features enabled for the platform and signed-in account. Build from the current working tree after the last relevant change, including local edits. Shared UI edits require rebuilding Windows, the web bundle and the Android APK. Focused tests and `cargo check` alone cannot establish which code is running.

Build serially, closing the desktop executable before replacing it:

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- dev -- cargo build --locked -p boardcraft-mobile-edit-host -p boardcraft-desktop
cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web
# In crates/web, with the pinned nightly active:
trunk build
```

`crates/web/rust-toolchain.toml` selects the nightly; `Trunk.toml` locks dependencies and publishes assets under `/web/`. Build output is `crates/web/dist`. The server snapshots those assets at startup: rebuild, restart the server, then reload Chrome to test new UI.

Start the persistent server in its own terminal:

```powershell
cargo run --locked -p boardcraft-mobile-edit-host -- serve --database $env:RUSTDAY_DATABASE_URL --bind 127.0.0.1:5085 --web crates/web/dist
```

If port 5085 is already occupied, identify its listener before rebuilding. Stop only the verified application server, then restart it with the same database and the freshly built web bundle. A server restart preserves board data but resets browser session bindings. Relaunch Windows from the actual Cargo output directory. Check that the running desktop and listener paths match the builds you just made and that both processes started after their respective builds. The listener must also have started after the web build. Reload Chrome and confirm the dedicated Pixel is running the newly installed APK before reporting cross-platform results.

Ignored `.env` supplies `BOARDCRAFT_ADMIN_USERNAME=admin` and `BOARDCRAFT_ADMIN_PASSWORD=admin` for this local checkout; process environment overrides it. Do not commit database URLs or credentials. The existing local database helper can also launch the server with `cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- cargo run --locked -p boardcraft-mobile-edit-host -- serve --bind 127.0.0.1:5085 --web crates/web/dist`. Despite the helper's historical `rustday_test` database name, this application run uses its persistent `public` schema; it does not create/drop a fixture schema. Tests use their own isolated schemas.

Open Chrome at `http://127.0.0.1:5085/`. Native Windows uses `boardcraft-desktop <board-uuid>`, `boardcraft-desktop connect 127.0.0.1:5085 <board-uuid>` or `boardcraft-desktop browse 127.0.0.1:5085`. All three mount the same shared Workspace; no direct-database editor remains. Bare UUID uses `BOARDCRAFT_SERVER`, default `http://127.0.0.1:5085`; the override accepts `http://IPv4:port` or `IPv4:port`. Invalid configuration fails with usage/connect instructions, never a fallback renderer. Sign in with the configured local identity.

**Android target from 2026-12-02: boardcraft runs only on its own Pixel 10 emulator, alongside the reference app on a different Pixel.** Boardcraft's Android target is the spare Pixel AVD `Reference_Test_Pixel_16G` at `emulator-5556`; its AVD name is historical, and this Pixel is now the only boardcraft device. Do not install, launch or observe boardcraft on the old `Rustday_Edit_X64` regular/fixture emulator, on a physical phone, or on any other emulator. The reference app remains on `Reference_Test_Pixel_10_API_36_1` at `emulator-5554` and is never a boardcraft target. Always select the serial explicitly; do not replace the reference app, wipe either Pixel, or clear app data.

The full app means the shared Rust Workspace connected to the persistent application server/database, not a disposable viewer, synthetic board, control fixture or alternate renderer. It does not mean the port is feature-complete, or that mobile should expose desktop-only features absent from the reference mobile app. Mobile presents the reference mobile app's phone screens (native Home, Chats, My Work, Notifications and item, the board with native top controls, the floating tab bar and the screen-driven dock); Windows and browser present the reference app's desktop layout from the same shared UI.

Build the signed Android APK using the [existing Android packaging commands](../android/README.md#prepare-and-package). Each build must write a new APK path, so delete the superseded file once the install check passes: only the newest APK per ABI stays on disk, and nothing is kept for rollback. On this workstation, start the boardcraft Pixel with the installed image and private adb server:

```powershell
$env:ANDROID_AVD_HOME = 'C:\Users\The Owner\.android\avd'
$env:ANDROID_ADB_SERVER_PORT = '5039'
$env:ADB_SERVER_SOCKET = 'tcp:5039'
& 'E:\Users\The Owner\AppData\Local\Android\Sdk\emulator\emulator.exe' -avd Reference_Test_Pixel_16G -ports 5556,5557 -no-audio -no-snapshot -gpu host -no-boot-anim
```

Leave that emulator running. In another terminal, after Android finishes booting:

```powershell
adb -H 127.0.0.1 -P 5039 -s emulator-5556 install -r <signed-apk>
adb -H 127.0.0.1 -P 5039 -s emulator-5556 reverse tcp:5085 tcp:5085
adb -H 127.0.0.1 -P 5039 -s emulator-5556 shell am start -n dev.boardcraft.kitfixture/dev.gpui.mobile.GpuiInputActivity
```

The no-argument launch opens the full Workspace against `127.0.0.1:5085`; sign in normally on a fresh Pixel. To select the existing Review board directly, append `--es host 127.0.0.1 --ei port 5085 --es board 9556925d-ab54-4ad5-b093-a1356a437836`. The package ID `dev.boardcraft.kitfixture` and signing alias `fixture` are historical identifiers, not fixture-mode selection.

Android packaging now has one persistent development signing key, `.private/boardcraft-phone-debug.p12` (ignored), alias `fixture`, conventional development password `android`. `BOARDCRAFT_ANDROID_SIGNING_KEY` can point to that same key when it is stored elsewhere; relative paths resolve from the checkout. Missing keys are created once with ten-year validity; existing invalid keys cause an error and are never silently replaced. Keep/back up this key privately: losing it breaks in-place updates. This is development signing, not a production signing-secret design.

Use `install -r` for subsequent builds to preserve Android sign-in, Keystore state and drafts. Switching from the historical per-build key can require a one-time uninstall/reinstall; only do that with owner approval for the exact package/emulator. The Owner approved that one-time replacement of `dev.boardcraft.kitfixture` on `Rustday_Edit_X64` for this consolidation. The reference app and server data must stay intact. Android no-argument launches now browse the same loopback `5085` server (or build-configured `BOARDCRAFT_ANDROID_SERVER`); there is no offline fixture fallback.

Keep all three clients open against the same server while exercising existing screens. Restart only that server, using the same database, then check the same board and accepted changes. Browser session bindings are in memory and require sign-in after restart; native sessions remain in PostgreSQL. Missing product surfaces stay documented gaps.

## Cargo disk cleanup

Check free space on the build drive before large builds and again when finishing. Reuse the configured target directories. Build a release profile only when the task needs it. Keep all implemented product features enabled.

1. If usage grows quickly, measure the actual output directories. Check `target` (including the WASM target), `android/target`, `tools/target` and `tools/android/target` where present. Check for a configured `toolHome` or `CARGO_TARGET_DIR` override. Count each directory once.
2. Confirm the exact path and whether a build, running app or another session needs it. Leave active or uncertain outputs alone and report any deferred cleanup. Never stop a build to free space.
3. Once idle, remove superseded temporary outputs, unused release builds and stale `incremental` directories for profiles or targets no longer in use. Keep current binaries, reusable dependencies and active development caches. Avoid blanket `cargo clean` and preserve the shared Cargo registry and Git caches.
4. Recheck free space after cleanup. Report what was removed and how much space was recovered.

## Historical focused-development commands

The sections below record earlier disposable/legacy journeys, not the current full-app loop. The desktop Workbench/recovery/seed/native-smoke paths have been retired, and the current browser no longer supports the passwordless disposable-viewer binding. Use the persistent loop above and current shared Workspace tests instead.

`dev -- PROGRAM [ARG...]` prepares the workspace dependency and runs one child with the configured tool paths. On Windows, `postgres exec -- PROGRAM [ARG...]` also starts or reuses the local cluster and gives that child the disposable database URL. Neither changes the calling shell. For the examples below, define these PowerShell shortcuts once, or use their full Cargo commands:

```powershell
function bc { cargo run --locked --manifest-path tools/Cargo.toml -- @args }
function bcdb { bc postgres exec -- @args }
bc dev -- cargo build --locked -p boardcraft-desktop
$board = bcdb cargo run --locked -p boardcraft-desktop --example seed_board
$env:BOARDCRAFT_LOCAL_ACTOR = [guid]::NewGuid().ToString() # once per synthetic actor; reuse on reopen
bcdb cargo run --locked -p boardcraft-desktop -- $board
```

Only Computer Use and GPUI Kit tests verify UI. Use Computer Use for the live steps below; record the action and visible outcome. If an essential step cannot be observed, keep it pending. Builds, host requests and independent database reads answer different questions.

### Windows inline edit acceptance

To read a protected board from a running loopback host, use `boardcraft-desktop connect <loopback-port> <board-uuid>`. With no session configured, enter the existing account's identifier, choose **Next**, then enter the password and choose **Sign in**. Closing the window drops that interactive session from memory. The single-UUID command above opens the developer editor.

A Windows launcher that already holds an issued session can start the built desktop executable with a child-only environment (PowerShell 7+ below). `$sessionOrigin` is the origin associated with the token at issuance, **not** a value derived from the requested board or destination. It must match `http://127.0.0.1:<port>` exactly, without a trailing slash. Use a client process separate from the database-configured host.

```powershell
# $desktopExe is the built executable's path; the launcher holds the session pair in memory.
$child = [System.Diagnostics.ProcessStartInfo]::new($desktopExe)
$child.UseShellExecute = $false
$child.ArgumentList.Add('connect')
$child.ArgumentList.Add([string]$port)
$child.ArgumentList.Add([string]$board)
$child.Environment['BOARDCRAFT_SESSION_ORIGIN'] = $sessionOrigin
$child.Environment['BOARDCRAFT_SESSION_TOKEN'] = $sessionToken
$null = [System.Diagnostics.Process]::Start($child)
```

An incomplete, malformed or wrong-origin configuration opens interactive sign-in without contacting the host. A matching token must resolve and have access to the selected board. Revocation returns to sign-in; **Retry loading** after a connection failure uses the same session in memory. The desktop does not save credentials or update its environment.

On a connected board with edit access, double-click a name or focus it and press F2. Escape cancels; Enter or moving focus away submits a changed name. `Saving…` shows the submitted spelling until the host returns the committed name. Viewer names are disabled. If a Member loses write access during editing, the window reports the denial and checks read access again. Connected edits do not use the developer recovery directory.

Choose **Log out** on either an editable or read-only board. After the host acknowledges, the same window shows an empty **Username or email** field. Other sessions stay signed in. If the window shows **Could not log out**, it keeps the board available; click **Log out** to retry. This message does not prove the session is still valid. A fresh launch with the old, revoked session will ask you to sign in.

For failed-name recovery, reuse the same actor UUID, board UUID and local directory across launches. `BOARDCRAFT_LOCAL_ACTOR` is an explicit development context, not sign-in or board authorization. Without it, failure actions work only in the live window. Local files default to `%LOCALAPPDATA%\boardcraft\name-recovery`; override with `BOARDCRAFT_RECOVERY_DIR` (an absolute directory private to the local user). The graphical tests supply their own temporary directories and actors. No database configuration goes into the recovery file.

To check recovery manually, reject a blank name, close without dismissing and relaunch. The board should show the accepted label, failure reason, `Retry change` and `Dismiss`. Dismiss and reopen: the failure should be gone. If local recovery cannot be read, the board still shows its accepted names and a warning. New failures last only in that window. The unreadable file stays untouched; there is no in-app repair or discard action.

To check an **unsubmitted** draft, reuse the same actor, board and directory. Double-click the second name, replace it (or clear it), then close the window with the input still focused. Relaunch: the changed text should be in the focused input. Escape should show the latest accepted title and clear only that draft. Opening and closing an untouched input should leave nothing to restore. Without an explicit actor, drafts last only in the window.

Run the ordinary native acceptance tests serially in a graphical Windows session. They exclude the two board-link clipboard journeys:

```powershell
bcdb cargo test --locked -p boardcraft-desktop --features native-smoke --test windows_smoke -- --test-threads=1 --nocapture
```

The board-link journeys replace the system clipboard and paste through Kit inputs. Run them only in a dedicated graphical session with a fixture-only clipboard or during an agreed foreground and clipboard handoff for that run. Do not inspect or save previous clipboard contents. With that setup, use `cargo test --locked -p boardcraft-desktop --features attended-clipboard --test windows_smoke -- board_link --ignored --test-threads=1`.

The existing [`windows_smoke`](../crates/desktop/tests/windows_smoke.rs) tests exercise pointer and keyboard events on Kit controls. The name-edit fixture has two `Review` rows (IDs 42 and 17); fresh database connections check their identity, order, spelling and revisions. Submission counts distinguish an unchanged exit from a no-op transaction. These checks cover GPUI event routing, not physical input or pixel fidelity.

For a manual check, the `seed_board` example above creates a **new** synthetic board containing two rows titled `Review` and prints its UUID. To reopen, reuse `$board`; do not rerun the seed command.

1. Click the second name. It should have focus but no editor. Press F2 or double-click it, select its text and enter spaces only. Press Enter. Both labels should read `Review`, with focus on the second. Click `Retry change`; the same rejection should return. Click `Dismiss` to clear it.
2. Double-click the second `Review`. Replace it with ` Review artwork `, including the surrounding spaces, and press Enter. Check that the editor closes and the row shows `Saved` and `Review artwork` without the spaces. A fast commit may make `Saving…` too brief to observe; record only what you see.
3. Close the window normally. Run the desktop command again with the same `$board`; check that the two rows read `Review`, then `Review artwork`. Close the window before rebuilding on Windows.

With tools on PATH no configuration file is needed. To place child builds on another drive, create ignored `.private/dev.json` with `toolHome` pointing to a directory containing the rustup `rustup/` and `cargo/` homes. It also places `target/` there unless `CARGO_TARGET_DIR` is set. An optional `postgresBin` points to the folder containing `pg_ctl.exe`, `initdb.exe` and `psql.exe`. Every `target/` directory there is a cache, not an archive: one target per tool home, no `target-<run>` variants left behind, and a variant created for a one-off check is deleted when that check finishes. Nothing is kept for rollback.

### Loopback mobile edit service

With the disposable database active, run `cargo test --locked --workspace --test mobile_edit_service`. Each case seeds two `Review` rows in its own schema and starts the single-board host on `127.0.0.1:0` (OS-assigned port).

Run `cargo test --locked --workspace --test loopback_board_access` for the protected-host fixture. It signs in generated accounts in memory and supplies `EditClient::with_bearer` with the issued session. Starting the host with a board UUID or seeding a desktop board grants no access. Do not put a bearer on a command line or in a URL.

`GET /boards/{board}` returns ordered `{id,title,revision}` rows. `PUT /boards/{board}/items/{item}/name` takes JSON `{title,revision}` and returns the committed row. Both resolve the session and check the board grant on every call. Missing/rejected session: 401 (sign in); denied access: 403 (do not retry unchanged permissions); unavailable access check: 503 (retry later). Title rejection, revision conflict, missing records and unexpected board faults retain 422, 409, 404 and 500 respectively. This is a local fixture, not a deployed API.

The GET response header `boardcraft-board-access` describes access at read time: only a single `edit` value enables Windows name editing. `read`, a missing header or an unknown value leaves the board read-only. The PUT does not take a permission hint.

For multi-board discovery, start `Host::start_with_navigation(config, target)` and launch `boardcraft-desktop browse <loopback-port>`. Use the same exact-origin session configuration or interactive sign-in as `connect`. `EditClient::list_boards` calls `GET /navigation/boards` and returns `{id, workspace_id, name}` summaries in global board order. Click a board to read its items through `GET /navigation/boards/{id}`. This view is read-only. **Back to boards** loads the list again. After **Destination unavailable**, return to the list; after **No boards**, use **Refresh** to check for newly visible boards. A service fault offers **Retry board list**; session rejection requires sign-in. Ordinary `Host::start` serves neither navigation route. In both modes the direct `/boards/{id}` GET/PUT routes remain restricted to `target`.

In Windows browse, open a board and choose **Share** for its Board address. **Copy link** copies it to the clipboard. **Open in new window** reads that board independently. A recipient pastes the address into their own browse window and chooses **Open board link**. The connected origin must match and the recipient must already have access. After a denial, they can submit the same address again if access changes.

### Browser viewer

Install the [web crate's pinned nightly and wasm target](../crates/web/rust-toolchain.toml), [Trunk and matching wasm-bindgen](../crates/web/Trunk.toml). Launch the [Rust viewer](../crates/mobile-edit-host/examples/web_board_view.rs) in a terminal:

```powershell
rustup toolchain install nightly-2026-10-31 --target wasm32-unknown-unknown
cargo install trunk --version 0.22.2 --locked
cargo install wasm-bindgen-cli --version 0.2.130 --locked
cargo run --locked --manifest-path tools/Cargo.toml -- viewer
```

The viewer opens the board list in your default browser as the fixed local owner. Choose **Review** (two Work groups and an empty Reserve) or **Backlog** (no items). The terminal also prints the loopback URL for another browser. Refreshing or opening a new tab uses that same identity. To verify persistence across client restarts, close the tab and reopen its board URL while the host is still running. Press Enter in the terminal to stop the host and drop its fixture. After a source change, stop the old viewer and rerun `viewer`: the host snapshots assets at startup.

For a failed-save check in Chrome, open the second Review for editing. Set only the viewer tab offline in DevTools, submit a new name and check that its previous label returns. Restore networking: no save should happen by itself. Click **Retry change** and reopen the board in a new tab. The sibling should still be Review. A retry reads `GET /web/api/navigation/boards/{board}/items/{item}/name` before submitting the retained spelling. A read-only or missing row must not be written.

For an unattended live check, launch `cargo run --locked --manifest-path tools/Cargo.toml -- viewer --for-seconds 180` in a background terminal. After setup it prints the loopback URL and serves for the requested 1–900 seconds, even with stdin closed. It does not open the default browser. Open the URL in Chrome while the viewer is running; let it exit and drop its synthetic schema. Never terminate processes by name or wildcard: the parent runner may be using the same executable.

Use Chrome DevTools MCP or Computer Use to rename the second of the two **Review** items, reopen the board and compare both names. If visual tools are unavailable, record the missing observation. A URL or successful exit is not evidence of what was on screen. Use GPUI Kit tests for control behavior. For authorization, scope, commits and rollback run the existing host tests against the disposable database:

```powershell
bcdb cargo test --locked -p boardcraft-mobile-edit-host --test loopback_board_access
```

The `pending` browser outcomes recorded in the older packet notes are observations still needed on the current client, not test targets. Do not recreate a CDP driver, use OCR or substitute another GUI harness. The earlier browser suites are historical.

### Shared component work

When an interaction is missing, add it to `crates/boardcraft-ui` rather than to a client. Each control keeps a runnable example and interaction tests, and must build for native and wasm:

```powershell
cargo test --locked -p boardcraft-ui
cargo run --locked -p boardcraft-ui --example heading_drag
cargo +nightly-2026-10-31 build --locked -p boardcraft-ui --target wasm32-unknown-unknown
```

Record the control in [the register](gpui-components.md). Do not embed HTML/CSS/JS/React/TSX, a webview or a DOM overlay to avoid the shared work.

### Android native host

Android uses Kit `=0.11.0` with the [pinned mobile host and compatibility patch](../android/patches/README.md). A packaged APK is not live UI evidence. The frame, edit, browse and cross-client reopen drivers are retired. For a live check use Computer Use on the visible dedicated emulator; keep authorization and store readbacks separate.

### Historical Android emulator edit gate (not the current app target)

The old `Rustday_Edit_X64` probe instructions below are historical. Do not use them to run or accept the full application: use the separate boardcraft Pixel in the persistent application loop above.

Planning preflight (2026-11-26): the installed API 36.1 x86_64 image booted on a fresh, isolated AVD with WHPX. The Rust target plus NDK r27c API 28 linker produced a runnable Android executable. A temporary read-only caller of the existing `EditClient` read through `adb reverse` to the production 04 host; PostgreSQL independently returned the same two ordered IDs, titles and revisions. The mapping, device probe and schema were removed. This did not exercise a save or any Kit UI.

For the non-UI Android emulator probe, install `rustup target add x86_64-linux-android`. Set `ANDROID_HOME` to the SDK with the image and emulator (SDK roots can differ); put **that SDK's** `platform-tools` on PATH. Set `CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER` to the NDK's `toolchains/llvm/prebuilt/windows-x86_64/bin/x86_64-linux-android28-clang.cmd`. NDK and emulator need not be in the same SDK. No cargo-ndk, Gradle, signing or network deployment is needed here. Use existing licenses only.

Create `Rustday_Edit_X64` **once** in a separate `ANDROID_AVD_HOME` on a volume with space; use the installed x86_64 image, no account or personal data. Example: `avdmanager create avd -n Rustday_Edit_X64 -k "system-images;android-36.1;google_apis_playstore;x86_64"`. Do not overwrite an existing AVD. That AVD is retired; delete it and any scratch AVD (for example a `*-run` AVD made for one screenshot run) instead of keeping them. The only boardcraft AVD that stays on disk is `Reference_Test_Pixel_16G`, and the reference app keeps its own.

Use an exclusive loopback adb server. Choose three unused ports: a non-default server port and an adjacent even/odd console/transport pair **outside** other servers' emulator scan ranges. The emulator registers itself with the private server at startup; start the server first. Example (Windows PowerShell, in the activated shell):

```powershell
if (Get-NetTCPConnection -State Listen | Where-Object LocalPort -in 5039,5682,5683) { throw 'Choose unused ports' }
$env:ANDROID_ADB_SERVER_PORT = '5039'   # emulator startup notification
$env:ADB_SERVER_SOCKET = 'tcp:5039'     # clients and child processes
$env:ADB_USB = '0'; $env:ADB_EMU = '0'; $env:ADB_MDNS = '0'
$env:RUSTDAY_ANDROID_SERIAL = 'emulator-5682'
adb -L tcp:5039 start-server
if ($LASTEXITCODE) { throw 'Private adb startup failed' }
Start-Process emulator -ArgumentList '-avd Rustday_Edit_X64 -ports 5682,5683 -no-window -no-audio -no-snapshot -gpu swiftshader_indirect -no-boot-anim'
```

Allow up to three minutes for boot. In this same environment, use `adb -s $env:RUSTDAY_ANDROID_SERIAL` for device commands. Check `emu avd name`, `shell getprop sys.boot_completed` and `shell getprop ro.product.cpu.abi` for the exact name, `1` and `x86_64`. Keep both processes running through the probe. Afterwards, confirm the AVD name before issuing `emu kill`, and confirm the private server port and listener ownership before using `adb -P 5039 kill-server`. Never stop the shared daemon.

On Windows, platform-tools 36.0.0 and 37.0.3 both aborted on the second `reverse --no-rebind tcp:0` fixture: the device allocated a new listener, but the server still associated literal `tcp:0` with the first host port. After removing the actual listener and executable, the test checks that there are no remaining mappings, reconnects **only the selected transport**, repeats that emulator's registration on the private loopback server, and revalidates the AVD. No probe is replayed. To capture a server failure, start the private server in a second identically activated shell with `adb -L tcp:5039 nodaemon server` instead of `start-server` and inspect its stderr alongside Windows Application Error events.

Android emulator commands: the host test signs in a fixture Member with access and pipes its session to each probe via non-PTY stdin. No bearer is in adb arguments, the executable or a device file.

```powershell
bc dev -- cargo build --locked -p boardcraft-mobile-edit-client --bin android-edit-probe --target x86_64-linux-android
bcdb cargo test --locked -p boardcraft-mobile-edit-host --features android-smoke --test android_emulator_edit -- --test-threads=1
```

Use the cross-target debug executable from Cargo's target directory, never a host build. The runner gives each adb preflight 10 seconds and the focused host suite 10 minutes including compilation. The test itself must time out and reap hung adb children, parse successful **device** results, and fail if prerequisites disappear. It must not boot, wipe or stop any emulator. 05 acceptance specifies both journeys.

### Historical Android Kit journeys

The frame, edit and cross-client reopen handoffs describe earlier runs. For current acceptance, use Computer Use to observe the second item's editor, blank-name rejection, correction and save, then compare the resumed draft and the cold-reopened board with independent stored rows. A headless device probe cannot verify any of these screens.

### Disposable PostgreSQL

The product rename does not migrate PostgreSQL. Keep the existing cluster path, `rustday_admin` and `rustday_test` roles, database name and `RUSTDAY_TEST_DATABASE_URL`. The `rustday_migrations` table and `rustday.board.migrations` advisory lock are shared with earlier binaries so they see the same applied versions and serialize migrations. Do not create a second cluster or rename these identifiers. The ignored `.private/dev.json` tool settings are unchanged. Historical handoffs keep the command and package names actually tested at the time.

The helper uses `127.0.0.1:55437`, `%LOCALAPPDATA%\Rustday\postgres-dev`, SCRAM authentication and a non-superuser test login. Use `bcdb` to pass the database URL to the child and `bc postgres stop` when done; stopping preserves data. On startup failure inspect `server.log` in the cluster directory rather than deleting data or stopping another server. On other platforms supply the URL of a dedicated disposable PostgreSQL database directly.

The persistence test requires `RUSTDAY_TEST_DATABASE_URL` to explicitly name the dedicated `rustday_test` database. Its login must be able to create a schema. Each run uses a fresh schema and drops it on success; no fallback URL is used.

```powershell
bcdb cargo test --locked --workspace --test postgres_board
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
bcdb cargo test --locked --workspace
cargo test --locked --manifest-path tools/Cargo.toml
```

Build and test directly. The queue runner and unattended dispatch were removed; there is no `run`, `next` or `status` command to start.

## Change size

On a fresh clone, enable the repository's staged-size guard with `git config --local core.hooksPath .githooks` (integrate with existing hooks if you use your own). Run `git hook run pre-commit` to check without committing. It counts additions plus deletions across staged text, including lockfiles and docs; binary contents aren't line-counted. The ceiling is 20,000, not a minimum. Split large features at tested boundaries and avoid staging builds, captures or datasets. Cargo defaults to four concurrent jobs; on a constrained machine use `cargo build -j 2` or `-j 1`.
