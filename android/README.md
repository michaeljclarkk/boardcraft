# Android native shell

Run from the checkout root. Android is a separate locked Rust workspace. The app
mounts the shared Rust Workspace, with worker-driven HTTP session resolution and safe JNI Keystore
storage; it does not depend on the operator-tool crate. The original version-1
AES-GCM record, exact loopback-origin AAD, Keystore alias, atomic writes and
rejection/logout cleanup remain unchanged. The only compiled Java is the pinned
upstream transparent IME activity, not an app-authored session helper.

**From 2026-12-02, the full application runs only on a dedicated Pixel 10, not the old
`Rustday_Edit_X64` regular/fixture emulator or any other emulator or device.** On this workstation boardcraft uses
the existing `Reference_Test_Pixel_16G` AVD at `emulator-5556` (historical AVD name);
the reference app stays on its separate Pixel at `emulator-5554`. Do not install, launch or observe
boardcraft anywhere else. Use the persistent server
at `127.0.0.1:5085` and existing application data, never a disposable viewer or
synthetic fixture. The package name `dev.boardcraft.kitfixture` is historical;
the APK mounts the full shared Workspace, not a fixture screen. Full application
does not claim full port parity or identical desktop/mobile feature availability.

## Prepare and package

Use Git, Rust with `x86_64-linux-android` or `aarch64-linux-android`, JDK 21 (including `javac --release 8`),
Android SDK platform 36/build-tools 36.1.0 and an installed NDK with API 29 x86_64
compilers. Configure `ANDROID_HOME`, `JAVA_HOME` and these process variables:

- `CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER` and `CC_x86_64_linux_android`: the NDK's
  `toolchains/llvm/prebuilt/windows-x86_64/bin/x86_64-linux-android29-clang.cmd`.
- `CXX_x86_64_linux_android`: the adjacent `x86_64-linux-android29-clang++.cmd`.
- `AR_x86_64_linux_android`: the adjacent `llvm-ar.exe`.

```text
cargo run --locked --manifest-path tools/android/Cargo.toml -- prepare-mobile
cargo run --locked --manifest-path tools/android/Cargo.toml -- test-prepare-mobile
cargo build --locked --manifest-path android/Cargo.toml --target x86_64-linux-android --lib
cargo run --locked --manifest-path tools/android/Cargo.toml -- build-debug --output-apk <new-absolute-path>
cargo run --locked --manifest-path tools/android/Cargo.toml -- build-debug --abi arm64 --output-apk <new-absolute-path>
```

`build-debug` defaults to `x86_64`; `--abi arm64` builds `arm64-v8a` for a physical
device. Both ABIs link with 16 KB page alignment and `zipalign -P 16` so Android 16
does not put the app into compatibility mode.

The [preparation recipe](patches/README.md) validates the complete pinned source
and rejects tampering. Packaging reuses one ignored development signing key,
`.private/boardcraft-phone-debug.p12` (alias `fixture`, development password
`android`), creating it once if absent. `BOARDCRAFT_ANDROID_SIGNING_KEY` overrides
its location; keep the same key across builds and checkouts. Invalid keys fail
closed and are never replaced. Packaging verifies the signed APK and never
overwrites an output or contacts a device. The new path exists so a check cannot
reuse a stale artifact, not to build a history: after installing and verifying a
build, delete the APK it superseded, keeping only the newest file per ABI.
Nothing is retained for rollback.
There are no PowerShell helper entry points. General configured child commands use
`cargo run --locked --manifest-path tools/Cargo.toml -- dev -- <program> <args>`;
database children use `cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- <program> <args>`.

## Verify

```text
cargo fmt --manifest-path android/Cargo.toml -- --check
cargo test --locked --manifest-path android/Cargo.toml
cargo clippy --locked --manifest-path android/Cargo.toml --all-targets -- -D warnings
cargo clippy --locked --manifest-path android/Cargo.toml --target x86_64-linux-android --lib -- -D warnings
cargo run --locked --manifest-path tools/android/Cargo.toml -- check-device
```

Host tests exercise the production encrypted-record file code without compiling
the Android-only shell. They do not prove Android Keystore runtime compatibility.
The read-only device command's dedicated-emulator prerequisites are documented in
[operator tools](../tools/android/README.md); it does not install or drive the app.

UI verification uses GPUI Kit's Rust test support and Computer Use only. If
Computer Use cannot reach the target, record the UI check as unverified. Do not
replace the retired frame/edit/reopen/OCR journeys with another UI harness.
The no-argument app browses the persistent loopback server at `127.0.0.1:5085`
(or build-configured `BOARDCRAFT_ANDROID_SERVER`). Explicit board/host/port extras
select that same shared Workspace; no synthetic offline board is rendered.
The shared mobile sign-in also has a `Boardcraft server URL` field, prefilled with the
shell's current origin. A valid `http://host:port` (IPv4 literal, `localhost`, or a
hostname that resolves to IPv4) is validated by the shared parser and remembered in
the app's no-backup storage, so a later no-extra launch uses that PC server. The
host must listen on an address the phone can reach (`--bind 0.0.0.0:5085` for a LAN
phone) and accepts a numeric IPv4/`localhost` authority on that port.
Use `adb -H 127.0.0.1 -P 5039 -s emulator-5556 reverse tcp:5085 tcp:5085`
on the boardcraft Pixel and `install -r` with
subsequent APKs signed by the same key. See the [persistent development
loop](../docs/development.md#persistent-application-development-loop). No lifecycle
or session behavior is proved by packaging or host-only tests.
