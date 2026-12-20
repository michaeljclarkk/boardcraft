# Run Boardcraft on Windows

Use PowerShell at the checkout root. Install Git, [rustup](https://rustup.rs/) with x64 MSVC,
Visual Studio’s **Desktop development with C++** workload, Windows SDK, CMake and native
PostgreSQL with server and client tools. Have `tar` and `curl` on PATH. Add PostgreSQL’s
`bin` directory to PATH or [set postgresBin](configuration.md#local-postgresql).

## Build the clients and server

Install the [pinned Trunk version](../crates/web/Trunk.toml) once. Prepare the patched
sources before running root Cargo commands on a clean checkout.

```powershell
cargo install trunk --version 0.22.2 --locked
cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web
cargo build --locked -p boardcraft-server -p boardcraft-desktop
Push-Location crates/web
trunk build
Pop-Location
```

Build from `crates/web` so rustup selects the [browser nightly](dependencies.md#toolchain-policy).
The output is `crates/web/dist`. Close the Windows app before replacing its executable.

## Start the workspace

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- cargo run --locked -p boardcraft-server -- serve --bind 127.0.0.1:5085 --web crates/web/dist
```

Keep the terminal open. The helper starts a persistent local development cluster.
For your own database use [direct startup](deployment.md) instead.

1. On first start, save the temporary password printed for `admin`.
2. Open [Boardcraft](http://127.0.0.1:5085/). Choose a different password of at least
   eight characters. The server creates a session only after the change commits.
3. Open **My Workspace → Welcome to Boardcraft**. In another terminal launch Windows
   with `.\target\debug\boardcraft.exe browse 127.0.0.1:5085` and sign in to the same board.

For subsequent runs, reuse the database. To stop, exit the clients and press Ctrl+C
in the server terminal. When no other process needs the helper cluster, run
`cargo run --locked --manifest-path tools/Cargo.toml -- postgres stop`.

## Android

Follow [Prepare and package](../android/README.md#prepare-and-package). Use the dedicated
Boardcraft emulator with its configured `ANDROID_AVD_HOME` and private ADB server.
Check `BOARDCRAFT_ANDROID_SERIAL` before installing. The example uses port 5039 and
serial `emulator-5556`. Replace the APK path with the new signed build.

```powershell
adb -H 127.0.0.1 -P 5039 -s emulator-5556 install -r <signed-apk>
adb -H 127.0.0.1 -P 5039 -s emulator-5556 reverse tcp:5085 tcp:5085
adb -H 127.0.0.1 -P 5039 -s emulator-5556 shell am start -n com.mjc.boardcraft/dev.gpui.mobile.GpuiInputActivity
```

Choose `http://127.0.0.1:5085` on the sign-in screen. Preserve app data and the development
signing key between builds. See [testing](testing.md) for live checks.

## Cargo disk cleanup

Check free space before large builds and at the end. Reuse targets and build only the
profiles needed. Measure root `target` (including WASM), Android and both tools targets,
accounting for `toolHome` and `CARGO_TARGET_DIR` overrides. Count each path once.

Confirm paths and active users first. Never interrupt a build or clear active or uncertain
files. Remove idle temporary `target-*` variants, obsolete builds and stale `incremental`
directories for unused profiles. Keep reusable dependencies, current outputs and Cargo’s
Git and registry caches. Avoid blanket `cargo clean`. Report recovered space or deferred cleanup.
