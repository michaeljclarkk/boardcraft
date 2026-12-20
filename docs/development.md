# Local development

Run commands from the checkout root. On Windows use x64 MSVC Rust, Visual Studio’s **Desktop development with C++** workload, a Windows SDK and CMake. Install Cargo via [rustup](https://rustup.rs/); the checked-in toolchain files pin Rust, rustfmt, Clippy and the required targets as described in the [dependency policy](dependencies.md#toolchain-policy). Preparing the workspace uses Git, tar and (on a cache miss) curl. Use native PostgreSQL for local development. The helper needs its server and client binaries.

## Product identity

Boardcraft is the product name on every surface. Its permanent client and service names are:

| Surface | Identity |
|---|---|
| Windows executable | `boardcraft.exe` (package `boardcraft-desktop`) |
| Server executable | `boardcraft-server.exe` (package `boardcraft-server`) |
| Shared native/browser client library | package `boardcraft-client` |
| Shared application UI | package `boardcraft-ui` |
| Browser | Boardcraft, served by `boardcraft-server` under `/web/` |
| Android package | crate `boardcraft-android`, library `libboardcraft_android.so` |
| Android application ID | `com.mjc.boardcraft` |
| Android FileProvider authority | `com.mjc.boardcraft.fileprovider` |
| Android intent action | `com.mjc.boardcraft.BROWSE` |
| Windows application identity | `com.mjc.boardcraft.desktop` |
| Deep link scheme | `boardcraft://` |

All workspace crates share the version in the root `Cargo.toml`. The Android workspace and `android/AndroidManifest.xml` use the same version: currently `0.1.0`, version code `1`. The Windows version resources in `crates/desktop/assets/boardcraft-version.rc` and `crates/boardcraft-server/assets/boardcraft-server-version.rc` carry the same version in the built executables. Change the workspace versions, manifest `versionName`/`versionCode`, and both Windows version resources together for a release, then rebuild their `.res` files.

Application-owned storage uses Boardcraft names:

- Windows remembers the chosen server in `%LOCALAPPDATA%\Boardcraft\server-url.txt` and keeps per-origin drafts under `%LOCALAPPDATA%\Boardcraft\`.
- Android keeps its encrypted session, saved server URL and drafts in the app-private no-backup directory. The application ID gives this storage a permanent sandbox.
- The local database helper uses `%LOCALAPPDATA%\Boardcraft\postgres-dev`, with `boardcraft_admin` and `boardcraft_test` roles and the `boardcraft_test` database.

Environment variables read by Boardcraft use the `BOARDCRAFT_` prefix. The common local variables are `BOARDCRAFT_DATABASE_URL`, `BOARDCRAFT_TEST_DATABASE_URL`, `BOARDCRAFT_SERVER`, `BOARDCRAFT_ANDROID_SERVER` and `BOARDCRAFT_ANDROID_SERIAL`. Run `git grep -n 'BOARDCRAFT_' -- crates android tools` for the complete set used by a particular feature.

## Local PostgreSQL

In ignored `.private/dev.json`, point `postgresBin` at the PostgreSQL bin directory. The default engine is `postgres` on loopback port 55437. An optional absolute `postgresRoot` selects a separate data and credential directory. Keep that setting stable. Changing roots or engines does not transfer data. An older cluster with different role names needs an explicit upgrade or dump and restore. Never reinitialize it in place.

`postgres start|stop|exec` operate on the selected engine. The helper checks the local cluster and unprivileged login, then supplies both database environment variables to the child. A checkout `.env` may still point at a different database. Check the endpoint before running the server directly or resetting credentials. The earlier WSL experiment requires explicit `databaseEngine` set to `pgrust`, a `pgrustDistro` and the existing container and credentials. See [deferred work](deferred.md).

## Installation and recovery

Start against an empty dedicated PostgreSQL database with schema creation privileges. First startup creates `admin` with the Owner role, My Workspace and Welcome to Boardcraft. Save the one-time password from the interactive terminal. For unattended setup, pass `--credentials-file PATH` with a **new** filename in an operator-only directory outside the web bundle. Windows inherits the directory ACL. Unix creates a mode 0600 file. Remove it after use. Redirected stdout alone cannot receive a password.

Sign in with the temporary password and choose a different one of at least 15 characters. No session is issued until the change commits. For local recovery, run `boardcraft-server reset-password USERNAME` with the same database configuration and optional file argument. This replaces an active owner's password and revokes existing sessions. Restarting never resets credentials or recreates removed content.

## Database migration policy

- Use lower snake case, plural names for collections, `id` for primary identities, `<entity>_id` for references and `<table>_<purpose>` for indexes. Preserve names used in constraints, queries and historical migrations until consumers can move together.
- Add a numbered SQL file to the owning crate. Never edit applied migrations or recycle numbers. Board versions live in `boardcraft_migrations`, jobs in `boardcraft_jobs_migrations`. Board version 53 is reserved for earlier account settings. Retain the in-place legacy ledger conversion. Account and server baselines through 5 and 29 use `boardcraft_account_migrations` and `boardcraft_server_migrations`. Apply subsequent versions under the component advisory lock and commit their records with the SQL.
- Server 0030 records installation state **before** schema creation. Existing schemas start provisioned even when empty. A fresh installation stays pending through component migrations. Its owner, workspace, board and completion flag commit together after credential delivery. Retry interrupted setup with a new file path. Never infer a fresh installation from missing users or boards.
- Test fresh creation, upgrades from populated older schemas, repeat startup and rollback on errors. Require a recoverable backup before destructive upgrades. Prefer additive changes and retire old storage only after checking readers, writes, triggers, constraints and data. Retain divergent historical timestamps.
- Stop writers for a coordinated backup. Use `pg_dump -Fc -f boardcraft.dump boardcraft` and restore into an empty, separately owned database with `pg_restore --exit-on-error --single-transaction --no-owner -d boardcraft_restore boardcraft.dump`. Substitute the real database names and configure the connection through PostgreSQL's client settings. Protect dumps like live data. Back up deployment configuration, API key protection material and any external storage separately. Database attachments travel with the dump.
- Start the matching server against the isolated restore with outbound integrations disabled or isolated. Compare accounts, boards, attachments, saved views and migration records. Verify sign-in and a second restart before switching databases. For rollback, use the matching binary and pre-upgrade backup. Do not run older code against a newer schema.

## Persistent application development loop

Use one persistent database and one application listener for Windows, Chrome and Android. Existing local board IDs are supplied by the server or chosen in the interface; do not create a replacement database for a normal product check.

Verify the product with all implemented features enabled for the platform and signed-in account. Build from the current working tree after the last relevant change, including local edits. Shared UI edits require rebuilding Windows, the web bundle and the Android APK. Focused tests and `cargo check` alone cannot establish which code is running.

Build serially, closing the desktop executable before replacing it:

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- dev -- cargo build --locked -p boardcraft-server -p boardcraft-desktop
cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web
# In crates/web, with the pinned nightly active:
trunk build
```

`crates/web/rust-toolchain.toml` selects the browser-only nightly; `Trunk.toml` locks dependencies and publishes assets under `/web/`. Build output is `crates/web/dist`. The server snapshots those assets at startup: rebuild, restart `boardcraft-server`, then reload the browser to test new UI. The [dependency policy](dependencies.md#sources-preparation-and-lockfiles) explains the ignored prepared source directories and their setup commands; on a clean checkout, run `prepare-web` once before direct root Cargo commands.

Start the persistent server in its own terminal:

```powershell
cargo run --locked -p boardcraft-server -- serve --database $env:BOARDCRAFT_DATABASE_URL --bind 127.0.0.1:5085 --web crates/web/dist
```

Like the desktop client, the server loads the ignored `.env` at the checkout root when no process environment overrides it. Keep credentials out of source control. The helper can also launch the server:

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- cargo run --locked -p boardcraft-server -- serve --bind 127.0.0.1:5085 --web crates/web/dist
```

If port 5085 is already occupied, identify its listener before rebuilding. Stop only the verified Boardcraft server, then restart it with the same database and freshly built web bundle. A server restart preserves board data but resets browser session bindings. Relaunch Windows from the actual Cargo output directory. Check that the running desktop and listener paths match the builds you just made and that both processes started after their respective builds. Reload the browser and confirm the dedicated Android device is running the newly installed APK before reporting cross-platform results.

Open [http://127.0.0.1:5085/](http://127.0.0.1:5085/). The Windows client launches as a graphical application without a console in both debug and release builds. The server retains its console. Launch the client with any of these commands.

```powershell
target\debug\boardcraft.exe
target\debug\boardcraft.exe browse 127.0.0.1:5085
target\debug\boardcraft.exe connect 127.0.0.1:5085 <board-uuid>
```

A bare board UUID uses `BOARDCRAFT_SERVER`, default `http://127.0.0.1:5085`; the override accepts `http://IPv4:port` or `IPv4:port`. Invalid configuration fails with usage/connect instructions. Sign in with the configured local identity.

## Android

Android is a separate locked workspace. The app mounts the shared Rust UI, with worker-driven HTTP session resolution and safe JNI Keystore storage. Its package and library names are listed under [Product identity](#product-identity). The only compiled Java is the pinned upstream transparent IME activity.

Use the dedicated Boardcraft Android emulator or device selected by `BOARDCRAFT_ANDROID_SERIAL`; do not install or launch Boardcraft on another emulator that is running a different app under test. Always select the device serial explicitly and do not wipe its app data without a specific reason.

Prepare the pinned dependencies and build with JDK 21, Android SDK platform 36/build-tools 36.1.0 and NDK API 29 compilers. Configure `ANDROID_HOME`, `JAVA_HOME`, `CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER`, `CC_x86_64_linux_android`, `CXX_x86_64_linux_android` and `AR_x86_64_linux_android` as described in [Android setup](../android/README.md#prepare-and-package).

```powershell
cargo run --locked --manifest-path tools/android/Cargo.toml -- prepare-mobile
cargo run --locked --manifest-path tools/android/Cargo.toml -- build-debug --output-apk <new-absolute-path>
cargo run --locked --manifest-path tools/android/Cargo.toml -- build-debug --abi arm64 --output-apk <new-absolute-path>
```

Packaging reuses one ignored development signing key at `.private/boardcraft-android-development.p12` (alias `boardcraft`, development password `android`), creating it once if absent. `BOARDCRAFT_ANDROID_SIGNING_KEY` can point to the same key when stored elsewhere; relative paths resolve from the checkout. Missing keys are created once with ten-year validity. Existing invalid keys cause an error and are never silently replaced. Keep and back up this key privately: losing it prevents in-place updates. This is development signing, not a production signing-secret design. Each build writes a new APK path so a check cannot reuse a stale artifact; after installing and verifying a build, delete the superseded APK and keep only the newest file per ABI.

On the workstation with an installed emulator, start it with the project’s configured `ANDROID_AVD_HOME` and private ADB server, then install and launch:

```powershell
adb -H 127.0.0.1 -P 5039 -s emulator-5556 install -r <signed-apk>
adb -H 127.0.0.1 -P 5039 -s emulator-5556 reverse tcp:5085 tcp:5085
adb -H 127.0.0.1 -P 5039 -s emulator-5556 shell am start -n com.mjc.boardcraft/dev.gpui.mobile.GpuiInputActivity
```

The no-argument launch opens the shared Workspace against the remembered Boardcraft server URL, or `127.0.0.1:5085` when none has been chosen. `BOARDCRAFT_ANDROID_SERVER` can configure a different endpoint at build time. Explicit board/host/port extras select a server without changing the persistent session model. The mobile sign-in has a `Boardcraft server URL` field, prefilled with the current origin. A valid `http://host:port` is validated by the shared parser and remembered in app-private no-backup storage. The server must listen on a reachable address (`--bind 0.0.0.0:5085` for a LAN device) and accepts a numeric IPv4 or `localhost` authority on its listening port.

Android packaging and host tests do not prove Keystore runtime behaviour or a screen. Use Computer Use to inspect the running device and GPUI Kit tests for shared control behaviour. Record any platform you could not observe.

## Checks

Run focused tests for the rules and identities you change, plus formatting and the builds for affected clients:

```powershell
cargo fmt --all -- --check
cargo fmt --manifest-path android/Cargo.toml -- --check
cargo fmt --manifest-path tools/android/Cargo.toml -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked --manifest-path tools/Cargo.toml
cargo test --locked --manifest-path tools/android/Cargo.toml
cargo test --locked --manifest-path android/Cargo.toml
```

Database-backed tests require `BOARDCRAFT_TEST_DATABASE_URL` to name a disposable `boardcraft_test` database. Its login must be able to create a schema. Each run uses a fresh schema and drops it on success; no fallback URL is used. The helper passes that URL:

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- cargo test --locked --workspace
```

UI verification uses only Computer Use on running native/browser/Android windows and GPUI Kit tests for control behaviour. Do not add a browser/GUI driver, OCR, CDP, accessibility mirror or substitute harness.

## Cargo disk cleanup

Check free space on the build drive before large builds and again when finishing. Reuse the configured target directories. Build a release profile only when the task needs it. Keep all implemented product features enabled.

1. If usage grows quickly, measure the actual output directories. Check `target` (including the WASM target), `android/target`, `tools/target` and `tools/android/target` where present. Check for a configured `toolHome` or `CARGO_TARGET_DIR` override. Count each directory once.
2. Confirm the exact path and whether a build, running app or another session needs it. Leave active or uncertain outputs alone and report any deferred cleanup. Never stop a build to free space.
3. Once idle, remove superseded temporary outputs, unused release builds and stale `incremental` directories for profiles or targets no longer in use. Keep current binaries, reusable dependencies and active development caches. Avoid blanket `cargo clean` and preserve the shared Cargo registry and Git caches.
4. Recheck free space after cleanup. Report what was removed and how much space was recovered.
