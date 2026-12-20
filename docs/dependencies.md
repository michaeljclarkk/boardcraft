# Dependencies, forks and Rust toolchains

Boardcraft pins Rust toolchains and dependency versions so contributors can reproduce builds
across Windows, the browser and Android.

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

Android also uses a patched [gpui-mobile host](../android/patches/README.md) for renderer
compatibility, keyboard input, Back navigation and touch gestures. The [source manifest](../android/patches/gpui-mobile.json)
pins the upstream commit, patch checksum and resulting Git tree.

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

## Dependency features

- The root workspace enables GPUI Kit's `component` and `assets` features. Its clients do not need X11.
- The shared `ureq` configuration enables JSON. The server also enables `rustls` for model discovery.
- Board imports and exports use ZIP 9, the same major version as `calamine` and `craft-zip`.

When reviewing duplicate versions, check which upstream crates require them. For example,
the PDF renderer and `glifo` rely on different versions of `vello_common`. Forcing a single
version would bypass the PDF renderer's coverage hooks.

## Licences and attribution

Boardcraft accepts permissive licences (MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
Zlib, BSL-1.0, 0BSD, Unicode-3.0, Unlicense, CC0-1.0, CDLA-Permissive-2.0 and the IJG terms)
and unmodified MPL-2.0. New dependencies under strong copyleft or source-available terms require explicit project approval.

- The only MPL-2.0 package in the supported runtime graphs is the unmodified `option-ext` 0.2.0
  crate (transitively through `dirs-sys` on Windows and Android). Its source and licence links
  are recorded in [NOTICE](../NOTICE), and its unmodified upstream licence text is
  [LICENSE-MPL-2.0.txt](../LICENSE-MPL-2.0.txt). Do not patch or vendor this crate without
  revisiting the notice.
- When a dependency offers multiple licences, use the permissive alternative. Boardcraft uses
  `gpui-mobile` and its compatibility patch under Apache-2.0. See the [Android patch notes](../android/patches/README.md)
  and [NOTICE](../NOTICE). Before distributing the Android app, confirm the licence choice with counsel.
- Existing special notices remain required: the bundled fonts and icons, the craft-libs
  attribution and its embedded PDF/image data, the `jpeg-encoder` IJG notice, and the Windows
  shader notices. `NOTICE` and `ATTRIBUTION.md` are the canonical places for those terms.

The binary distribution still needs a complete notice bundle. Before release, collect the
copyright notices and licence texts for the exact versions shipped. Check `ring` (Apache-2.0 and ISC with BoringSSL
notices), `rustls-webpki` and `untrusted` (ISC), `encoding_rs` (WHATWG BSD-3-Clause data),
`brotli` (BSD-3-Clause and MIT), the Unicode/ICU data (Unicode-3.0) and `webpki-roots`
(CDLA-Permissive-2.0). Use the relevant lockfile to identify versions and the package sources to locate licence files.
