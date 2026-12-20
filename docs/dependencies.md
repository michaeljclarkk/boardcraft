# Dependencies, forks and Rust toolchains

This is Boardcraft's dependency and Rust toolchain policy. The Owner chose these rules on
2026-12-20. Apply them to the root workspace, the separate Android workspace, both tool
workspaces and any prepared dependency source.

## Toolchain policy

- The root `rust-toolchain.toml` pins stable Rust **1.100.1** with the minimal profile, Clippy,
  rustfmt and the `x86_64-linux-android` and `aarch64-linux-android` targets. It applies to the
  server, Windows client, both tool workspaces and the Android workspace.
- `crates/web/rust-toolchain.toml` is the only toolchain exception. It pins
  **nightly-2026-10-31** with Clippy, rustfmt and the `wasm32-unknown-unknown` target because the
  locked `wasm_thread` dependency requires `stdarch_wasm_atomic_wait`. Run browser builds and
  checks from `crates/web` so this override applies. Do not run another workspace on nightly.
- `rustup` reads the files and installs missing pinned toolchains, components and targets. Use
  `rustup show active-toolchain` from the root and from `crates/web` to check the two selections.
- Change a dated pin only as a deliberate dependency update. Update the pin and the dependency
  that requires it together, then repeat the formatting, Clippy, test and platform-build checks
  in [development.md](development.md#checks). Do not rely on a developer's default toolchain.

## Sources, preparation and lockfiles

All dependency sources are public crates.io archives or public Git commits. Manifests use only
repository-relative paths for local crates and prepared sources; they contain no absolute machine
paths, private registries or branch references. A first build may fetch dependencies. After those
sources are cached, the committed lockfiles are used for offline builds.

The root and Android manifests patch several crates to paths under ignored `.deps/` directories.
Those directories are generated, not tracked:

- Run `cargo run --locked --manifest-path tools/Cargo.toml -- prepare-web` before direct root
  Cargo commands on a clean checkout. It downloads the pinned public crate archives into
  `crates/web/.deps/`, applies the tracked patches and verifies checksums and tree hashes.
- Run `cargo run --locked --manifest-path tools/android/Cargo.toml -- prepare-mobile` before
  direct Android Cargo commands. It fetches the exact public `gpui-mobile` commit, applies the
  tracked compatibility patch and verifies its recorded patch checksum and Git tree. It also
  prepares the shared GPUI core sources. `build-debug` invokes preparation automatically.
- `tools dev` invokes `prepare-web` automatically. Never edit a prepared directory; change its
  tracked recipe instead. The preparation tools refuse an unowned or modified directory.

Use `--locked` for builds, checks and tests. The committed lockfiles are `Cargo.lock`,
`android/Cargo.lock`, `tools/Cargo.lock` and `tools/android/Cargo.lock`. Update only the
lockfile affected by an intentional manifest change, review the package diff and rerun the
locked checks. Do not use a blanket dependency update as part of unrelated work.

## GPUI, cosmic-text and Android host overrides

Every `[patch.crates-io]` entry is listed here. Root and Android carry the shared GPUI and
PDF/rasterizer overrides; the browser and Windows backend overrides are root-only.

| Patch entry | Workspaces | Source and why the change is required |
|---|---|---|
| `gpui-pre` 0.3.14 | root, Android | Prepared from the crates.io archive with `tools/patches/gpui-pre.patch`. It carries the source timestamp into recognized touch-drag events, so batched touch input retains real gesture timing. |
| `gpui-pre-wgpu` 0.3.14 | root, Android | Prepared with `tools/patches/gpui-pre-wgpu.patch`. It keeps shaping, metrics and glyph rasterization on the same variable-font weight/style coordinates, including the real italic and oblique faces Android's Roboto exposes, and chooses GL texture-instance transport from adapter capabilities instead of the target alone. |
| `cosmic-text` 0.19.0 | root, Android | Prepared with `tools/patches/cosmic-text.patch`. It applies `ital` and `slnt` axes while selecting a face, matching the weight/style coordinates used by the renderer for variable-style fonts. |
| `gpui-pre-web` 0.3.14 | root only | Prepared with `tools/patches/gpui-pre-web.patch`. It makes the hidden keyboard/IME conduit a single-line password input so browser accessibility text and suggestions do not expose application text, syncs the mirror after drawing, and supplies browser touch/pinch/timestamp dispatch needed by the shared touch UI. |
| `gpui-pre-windows` 0.3.14 | root only | Tracked vendor copy at `crates/desktop/vendor/gpui-pre-windows`, based on the crates.io 0.3.14 source. The upstream backend lacks Boardcraft's high-performance DXGI adapter preference, Windows toast delivery with activation/dismiss callbacks, and opt-in frame-timing display in the native title bar. Its supporting event, window and vsync changes live in the same tracked directory. |
| `hayro`, `hayro-interpret`, `hayro-syntax`, `hayro-jbig2`, `hayro-cmap`, `hayro-postscript` | root, Android | Overrides to the pinned `storytold/craft-libs` commit below. `craft-pdf` requires the patched rasterizer and interpreter; the fork adds PDF rendering behavior such as the coverage budget hooks that are not in the crates.io releases. `hayro-postscript` also has the recorded parser hardening. |
| `vello_cpu`, `vello_common` 0.0.8 | root, Android | Overrides to the same `craft-libs` commit. The hayro fork calls the coverage-budget hooks implemented in this Vello fork; the registry 0.0.8 releases do not provide them. A newer registry `vello_common` 0.0.9 is also present through `glifo`, so these are intentionally separate versions until the fork and its consumer can move together. |

The patched GPUI and cosmic-text crates are prepared from their checksummed crates.io archives.
`gpui-pre-windows` is the only tracked vendored Rust source tree. The generated Android host
patch lives in `android/patches/`; `gpui-mobile.json` records its public repository, revision,
patch SHA-256 and patched Git tree.

The Android `[patch."https://github.com/longbridge/gpui-mobile"]` entry points to that prepared
checkout. Its compatibility diff keeps the core/renderer pins aligned with GPUI Kit's 0.3.14
baseline, passes the Android surface configuration to the updated renderer constructor, routes
committed Enter/Done through the focused input action, and maps physical Space to GPUI's `space`
key while retaining literal text input. Details and reproduction commands are in
[the patch notes](../android/patches/README.md).

## craft-libs

`storytold/craft-libs` is a public external fork at full commit
`9888a585552d872ec94734daf064f96a0a25c41e`. Boardcraft depends on it directly for the shared
Files previews: pure-Rust PDF, audio, media/video, image codec, DOCX, XLSX, ZIP and Word model
handling. The same revision is used in both consuming workspaces. There is no Boardcraft-owned
fork to maintain; keep this commit pinned until the required behavior is available from an
upstream release, and then update all direct dependencies and both patch tables together.

The fork is needed because Cargo does not inherit a dependency workspace's `[patch.crates-io]`
table. `craft-libs` patches its vendored Hayro and Vello crates locally for the PDF backend used
by `craft-pdf`, so Boardcraft must repeat those overrides in the root and Android workspaces.
Its recorded sources and local patch notes are under the pinned checkout's `vendor/*/SOURCE.json`
files. Removing any of these overrides would silently replace the tested PDF backend with the
unpatched crates.io release.

## Current cleanup and audit

The 2026-12-20 audit covered the normal runtime closures for the server and Windows client, the
browser client, Android, and both tool workspaces. After the targeted cleanup:

| Closure | Packages | Repeated package names | Extra copies |
|---|---:|---:|---:|
| Windows server + desktop | 661 | 58 | 72 |
| Browser (WASM) | 552 | 30 | 39 |
| Android | 594 | 32 | 39 |
| Root tools | 41 | 0 | 0 |
| Android tools | 50 | 0 | 0 |

No unused direct dependency was found. The compiler's `unused_crate_dependencies` lint was run on
the workspace library or binary targets and the static import review found the same result.
The targeted manifest changes were:

- Make the root `gpui-kit` workspace dependency explicit: default features off with only
  `component` and `assets`. This removes the unused X11 feature from the native and browser
  feature sets without removing any application feature. The shared UI now uses the workspace
  version instead of repeating its version and features.
- Make `ureq` a workspace dependency with default features off and `json`; the server adds only
  `rustls`, which provider model discovery needs. Its unused default `gzip` feature is no longer
  enabled.
- Move the board ZIP writer/reader from major version 2 to 9, matching the ZIP 9 already used by
  calamine and craft-zip. The Monday account importer now handles ZIP 9's fallible entry-name
  accessor before validating names.
- Register the two Android Rust targets in the root toolchain file so checking Android under the
  pinned stable toolchain does not depend on another installed toolchain.

The root `Cargo.lock` went from 993 to 979 package entries. The ZIP consolidation removed
`zip` 2.6.1 and its six unique transitive packages; removing the X11 feature removed seven
Unix-X11 packages and `gethostname`. No package was added and no other version changed.

The remaining repeated versions are mainly transitive constraints from independent upstream
crates (for example `base64`, `rand`, `syn`, `windows`, `png`, `resvg`, and the two Vello
versions noted above). Collapsing them would require changing or overriding those upstream
dependencies without a demonstrated product benefit, so the targeted policy leaves them pinned
by the lockfiles.

## Licences and attribution

The audit found a declared SPDX licence for every resolved package. Boardcraft's policy allows
the permissive licences in these graphs (MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
Zlib, BSL-1.0, 0BSD, Unicode-3.0, Unlicense, CC0-1.0, CDLA-Permissive-2.0 and the IJG terms)
and unmodified MPL-2.0. New strong copyleft or source-available dependencies require an Owner
decision; they are not accepted by this policy.

- The only MPL-2.0 package in the supported runtime graphs is the unmodified `option-ext` 0.2.0
  crate (transitively through `dirs-sys` on Windows and Android). Its source and licence links
  are recorded in [NOTICE](../NOTICE), and its unmodified upstream licence text is
  [LICENSE-MPL-2.0.txt](../LICENSE-MPL-2.0.txt). Do not patch or vendor this crate without
  revisiting the notice.
- Where a licence expression offers a choice, use the permissive alternative. In particular,
  Boardcraft elects **Apache-2.0** for `gpui-mobile` (offered under GPL-3.0-or-later OR
  AGPL-3.0-or-later OR Apache-2.0), both for the upstream host and Boardcraft's compatibility
  patch. The upstream Cargo expression and its other licence files stay unchanged; the election
  is recorded in [NOTICE](../NOTICE) and the Android patch notes. Confirm this election with
  counsel before distributing the Android application.
- Existing special notices remain required: the bundled fonts and icons, the craft-libs
  attribution and its embedded PDF/image data, the `jpeg-encoder` IJG notice, and the Windows
  shader notices. `NOTICE` and `ATTRIBUTION.md` are the canonical places for those terms.

This review does not claim that a complete binary-release notice bundle already exists. The
release preparation in section 10 must collect the per-package copyright and licence texts for
all shipped crates, paying particular attention to `ring` (Apache-2.0 and ISC with BoringSSL
notices), `rustls-webpki` and `untrusted` (ISC), `encoding_rs` (WHATWG BSD-3-Clause data),
`brotli` (BSD-3-Clause and MIT), the Unicode/ICU data (Unicode-3.0) and `webpki-roots`
(CDLA-Permissive-2.0). The package sources and `Cargo.lock` provide the exact versions and
licence files for that release step.
