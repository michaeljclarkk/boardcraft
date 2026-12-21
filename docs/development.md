# Build and run Boardcraft

Run commands from the clone root. Install Git, [rustup](https://rustup.rs/), curl, tar
and a native compiler. Allow HTTPS downloads from crates.io, GitHub and Rust’s distribution
servers. Rustup selects the [pinned toolchains](dependencies.md#toolchain-policy).
A clean build needs no sibling checkout, database, local settings or device.

## Server only

On Ubuntu 24.04 or WSL install `build-essential ca-certificates git curl tar` and rustup.
On Windows use the MSVC prerequisites below. To prepare the patched sources, build the
locked server and check its command line without opening a database, run

```sh
cargo bc-server
cargo run --locked -p boardcraft-server -- --help
```

For other direct workspace Cargo commands, run `cargo bc prepare-web` once first.
The [Cargo aliases](../.cargo/config.toml) use the separate locked tools workspace.
Override parallelism with `CARGO_BUILD_JOBS` if needed.

## Build the clients and server

On Windows install Visual Studio’s **Desktop development with C++** workload, Windows SDK,
CMake and the x64 MSVC Rust toolchain. In PowerShell, install the
[pinned Trunk version](../crates/web/Trunk.toml) once, then build Windows, server and browser.

```powershell
cargo install trunk --version 0.22.2 --locked
cargo bc-build
Push-Location crates/web
trunk build
Pop-Location
```

Build from `crates/web` so rustup selects the browser nightly. The output is
`crates/web/dist`. Close the Windows app before replacing its executable.

## Release builds

Prepare pinned sources with `cargo bc prepare-web`. Build directly with the
locked toolchains. Use a fresh output path for each unsigned APK.

```powershell
cargo build --locked --release -p boardcraft-server -p boardcraft-desktop
Push-Location crates/web
trunk build --release
Pop-Location
cargo bc-android build-release --abi x86_64 --output-apk "$PWD/boardcraft-x86_64-unsigned.apk"
cargo bc-android build-release --abi arm64 --output-apk "$PWD/boardcraft-arm64-unsigned.apk"
```

Collect both executables from `target/release` and the matching browser
bundle from `crates/web/dist`. Trunk replaces that directory on each build.
Exclude PDBs, local settings, database files and keys. Follow the
[Android signing instructions](../android/README.md#prepare-and-package) and
[release checklist](testing.md#release-verification-checklist) before distribution.

## Build the Windows installer

Build the Windows, server and browser release outputs above first. Use the default
`target/release` directory. Set these absolute paths to clean x64 inputs. Use
WiX 3.14.1 binaries, the PostgreSQL 17 Windows binary archive with ICU 67 and
the Visual Studio 2022 x64 CRT redistributable folder.

```powershell
$env:WIX_BIN = 'C:\tools\wix314'
$env:PG_ROOT = 'C:\tools\pgsql'
$env:VC_CRT = 'C:\tools\Microsoft.VC143.CRT'
cargo bc installer
```

The tool generates the WiX artwork from the 192px Boardcraft launcher icon,
tests a disposable cluster twice and builds `out/Boardcraft-<version>-x64.msi`.
Use `cargo bc installer --output out/preview.msi` to keep a test build separate.
This is unsigned. Confirm redistribution terms
and sign the final artifacts before publishing. For installation and first sign-in
see [Windows setup](deployment.md#windows-installer).

## Start the workspace

Install native PostgreSQL with server and client tools. Put its `bin` directory on PATH or
[set postgresBin](configuration.md#local-postgresql). After building, run on Windows

```powershell
cargo bc-start
```

Keep the terminal open. The helper starts a persistent local development cluster.
For your own database use [direct startup](deployment.md) instead.

1. On first start, open the private setup link printed in the terminal within 15 minutes.
2. Enter your name, email, password and workspace name. Choose **Create workspace**.
   Return to [Boardcraft](http://127.0.0.1:5086/) to sign in again.
3. Check **Welcome to Boardcraft**. In another terminal launch Windows
   with `.\target\debug\boardcraft.exe browse 127.0.0.1:5086` and sign in to the same board.

For subsequent runs, reuse the database. To stop, exit the clients and press Ctrl+C
in the server terminal. When no other process needs the helper cluster, run
`cargo bc postgres stop`.

## Android

Follow [Prepare and package](../android/README.md#prepare-and-package) for JDK, SDK
and NDK prerequisites. Packaging needs no emulator. For live checks use a dedicated
x86_64 AVD and private loopback ADB server. Configure the
[device variables](../tools/android/README.md#prerequisites-and-ownership), including
`BOARDCRAFT_ANDROID_AVD` (the expected AVD name) and `BOARDCRAFT_ANDROID_SERIAL`.
Set `$apk` to the signed package path. Continue only if preflight succeeds.

```powershell
cargo bc-android check-device
if ($LASTEXITCODE) { throw "Check emulator settings" }
$adb = if ($env:BOARDCRAFT_ADB) { $env:BOARDCRAFT_ADB } else { "adb" }
$device = @("-H", "127.0.0.1", "-P", $env:ANDROID_ADB_SERVER_PORT, "-s", $env:BOARDCRAFT_ANDROID_SERIAL)
& $adb @device install -r $apk
& $adb @device reverse tcp:5086 tcp:5086
& $adb @device shell am start -n com.mjc.boardcraft/dev.gpui.mobile.GpuiInputActivity
```

Choose `http://127.0.0.1:5086` on the sign-in screen. Preserve app data and the development
signing key between builds. See [testing](testing.md) for live checks.

## Cargo disk cleanup

Check free space before large builds and at the end. Reuse targets and build only the
profiles needed. Measure root `target` (including WASM), Android and both tools targets,
accounting for `toolHome` and `CARGO_TARGET_DIR` overrides. Count each path once.

Confirm paths and active users first. Never interrupt a build or clear active or uncertain
files. Remove idle temporary `target-*` variants, obsolete builds and stale `incremental`
directories for unused profiles. Keep reusable dependencies, current outputs and Cargo’s
Git and registry caches. Avoid blanket `cargo clean`. Report recovered space or deferred cleanup.
