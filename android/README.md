# Android native shell

Run from the checkout root. Android is a separate locked Rust workspace. The app mounts the shared Rust Workspace, with worker-driven HTTP session resolution and safe JNI Keystore storage. It does not depend on the operator-tool crate. The original version-1 AES-GCM record, exact loopback-origin AAD, Keystore alias, atomic writes and rejection/logout cleanup remain unchanged. The only compiled Java is the pinned upstream transparent IME activity.

## Application identity

- Cargo package: `boardcraft-android`
- Native library: `libboardcraft_android.so`
- Application ID and package: `com.mjc.boardcraft`
- Launcher activity: `com.mjc.boardcraft/dev.gpui.mobile.GpuiInputActivity`
- FileProvider authority: `com.mjc.boardcraft.fileprovider`
- Application label: `Boardcraft`
- Version name follows the root workspace. The manifest tracks an increasing version code.

Session, server URL and draft data live in the app-private no-backup directory created for `com.mjc.boardcraft`. The application ID is permanent; changing it creates a new app with separate storage. Plan an explicit data transfer if that ever becomes necessary.

## Prepare and package

Use Git, Rust with `x86_64-linux-android` or `aarch64-linux-android`, JDK 21 (including `javac --release 8`), Android SDK platform 36/build-tools 36.1.0 and an installed NDK with API 29 compilers. Configure `ANDROID_HOME`, `JAVA_HOME` and these process variables:

- `CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER` and `CC_x86_64_linux_android`: the NDK’s `toolchains/llvm/prebuilt/windows-x86_64/bin/x86_64-linux-android29-clang.cmd`.
- `CXX_x86_64_linux_android`: the adjacent `x86_64-linux-android29-clang++.cmd`.
- `AR_x86_64_linux_android`: the adjacent `llvm-ar.exe`.

```text
cargo bc-android prepare-mobile
cargo bc-android test-prepare-mobile
cargo build --locked --manifest-path android/Cargo.toml --target x86_64-linux-android --lib
cargo bc-android build-debug --output-apk <new-absolute-path>
cargo bc-android build-debug --abi arm64 --output-apk <new-absolute-path>
cargo bc-android build-release --abi arm64 --output-apk <new-absolute-path>
```

Both commands default to `x86_64`. Use `--abi arm64` for `arm64-v8a`. Both ABIs link with 16 KB page alignment and use `zipalign -P 16`.

`build-release` builds optimized Rust and DEX, leaves debugging disabled and outputs an **unsigned** APK. It skips the development keystore. Sign a separate copy with the approved release identity using Android SDK `apksigner sign`, then run `apksigner verify --verbose` and check that `aapt dump badging` omits `application-debuggable`. Use a separate device for release testing to preserve development data.

### Debug signing

The [preparation recipe](patches/README.md) validates the complete pinned source and rejects tampering. Packaging reuses one ignored development signing key at `.private/boardcraft-android-development.p12` (alias `boardcraft`, development password `android`), creating it once if absent. `BOARDCRAFT_ANDROID_SIGNING_KEY` overrides its location; keep the same key across builds and checkouts. Invalid keys fail closed and are never replaced. Packaging verifies the signed APK and never overwrites an output or contacts a device. Each new path exists so a check cannot reuse a stale artifact; after installing and verifying a build, delete the APK it superseded and keep only the newest file per ABI.

There are no PowerShell helper entry points. General configured child commands use `cargo bc dev -- <program> <args>`; database children use `cargo bc postgres exec -- <program> <args>`.

## Verify

```text
cargo fmt --manifest-path android/Cargo.toml -- --check
cargo test --locked --manifest-path android/Cargo.toml
cargo clippy --locked --manifest-path android/Cargo.toml --all-targets -- -D warnings
cargo clippy --locked --manifest-path android/Cargo.toml --target x86_64-linux-android --lib -- -D warnings
cargo bc-android check-device
```

Host tests exercise the production encrypted-record file code without compiling the Android-only shell. They do not prove Android Keystore runtime compatibility. See [development](../docs/development.md) for the dedicated emulator setup, installation, server URL and session behaviour.

UI verification uses GPUI Kit’s Rust test support and Computer Use only. If Computer Use cannot reach the target, record the UI check as unverified. Do not add another UI harness. The no-argument app browses the remembered Boardcraft server URL, or `127.0.0.1:5085` when none is stored. `BOARDCRAFT_ANDROID_SERVER` configures a build-time default. Explicit board/host/port extras select that same shared Workspace; no offline board is rendered.

The shared mobile sign-in has a `Boardcraft server URL` field, prefilled with the shell’s current origin. A valid `http://host:port` is validated by the shared parser and remembered in app-private no-backup storage, so a later no-extra launch uses that server. The server must listen on an address the device can reach (`--bind 0.0.0.0:5085` for a LAN device) and accepts a numeric IPv4 or `localhost` authority on that port. Use [ADB reverse](../docs/development.md#android) and `install -r` with subsequent APKs signed by the same key. See the [persistent development loop](../docs/development.md#start-the-workspace). No lifecycle or session behavior is proved by packaging or host-only tests.
