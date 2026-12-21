# Testing

[Prepare the checkout](development.md#build-the-clients-and-server) first.
Run focused checks for the change. Use the full set below for release verification.

## Rust checks

Use the pinned stable toolchain at the repository root for formatting. Follow
the [Rust Style Guide](https://doc.rust-lang.org/style-guide/) with Rust 2024
and rustfmt defaults, including four spaces per indentation level. Use
`snake_case` for functions and variables, `UpperCamelCase` for types and
`SCREAMING_SNAKE_CASE` for constants. Run the formatting commands below without
`--check` to apply fixes. Keep generated and vendored sources untouched.

Run [Clippy](https://doc.rust-lang.org/clippy/usage.html) with its default lints.
Fix warnings before review. If a lint does not fit a particular function, use
a local `#[expect(..., reason = "...")]` and explain the constraint.

`cargo bc prepare-web` and `cargo bc-android prepare-mobile` prepare the patched
dependencies on a fresh checkout. To run the Windows checks manually, open
[Actions → Rust checks](https://github.com/michaeljclarkk/boardcraft/actions/workflows/checks.yml),
choose **Run workflow**, select the branch and confirm. Pushes and pull requests
do not start these checks.

```powershell
cargo fmt --all --check
cargo fmt --manifest-path android/Cargo.toml --all --check
cargo fmt --manifest-path tools/Cargo.toml --all --check
cargo fmt --manifest-path tools/android/Cargo.toml --all --check
foreach ($manifest in 'Cargo.toml', 'android/Cargo.toml', 'tools/Cargo.toml', 'tools/android/Cargo.toml') {
    cargo clippy --locked --manifest-path $manifest --workspace --all-targets --no-deps -- -D warnings
    if ($LASTEXITCODE) { throw "Clippy failed for $manifest" }
}
cargo build --locked -p boardcraft-server
cargo test --locked --lib -p boardcraft-core -p boardcraft-api -p boardcraft-board -p boardcraft-client
cargo test --locked --lib -p boardcraft-ui
cargo test --locked --manifest-path tools/Cargo.toml
cargo test --locked --manifest-path tools/android/Cargo.toml
cargo test --locked --manifest-path android/Cargo.toml
```

CI runs the full shared UI library suite. For paginated boards, check which rows are
loaded before the action. The table can prefetch an adjacent page before scrolling
and can load a jump destination while earlier reads are still pending.

Database-backed tests require `BOARDCRAFT_TEST_DATABASE_URL` to name a disposable `boardcraft_test` database. Its login must be able to create a schema. Each run uses a fresh schema and drops it on success. No fallback URL is used. The helper passes that URL:

```powershell
cargo bc postgres exec -- cargo test --locked --workspace
```

## Live workflows

Write each requirement as a starting state, an action and an observable outcome.
For example, if two items share a title and an editor renames one, only the
selected UUID changes title. The other item keeps its title after reload.
Use the same requirement on each supported client. Document any difference
that depends on presentation, input method or an unavailable OS facility.

Rebuild affected targets from the full working tree after the last edit. Shared UI
changes need Windows, WASM and Android builds. Confirm executable paths and start
times, restart the server with the new bundle, reload Chrome and install the new APK.
Keep all clients on one persistent development board with intended permissions enabled.

Use GPUI Kit tests for controls and Computer Use for visible results. Run the relevant
rows on each client that offers the action. Include failure feedback, preserved drafts
and retry. Record the build, action, observed result and any untested platforms.

| Try this | Check the result |
|---|---|
| Interrupt setup, issue a replacement link and create the workspace | Expired, replaced and reused links fail. A single owner, session and Welcome board exist. Restart doesn’t reseed deleted content. |
| Open all eight Welcome views on a fresh install | The board has 35 typed columns. Kanban and Charts agree on seven items and Map shows seven locations. |
| Change a Map filter or retry a failed Charts refresh with results already visible | The previous results stay visible without a loading screen while the request runs. A stale response or failed refresh leaves those results intact. |
| Rename one of two identically titled items, edit a cell, change status and move the parent | Selection follows the edited item. Its descendants move with it. The other item keeps its values. After reload, all clients show the saved order and status. Each change produces its intended activity and automation effects once. |
| Retry a stale edit, reconnect and repeat as a viewer | Conflicts retain recoverable input. Denied writes leave stored data unchanged. Reconnect resumes without duplicate effects. |
| Filter, sort, group and save a view, then reopen it | The saved settings return. Archive and restore an item within its board. |
| Import a workbook or account export, retry and export | Check mapped values and item counts after reload. A replay must not duplicate the import. |
| Post a mention, reply, react and attach a file | Check inbox delivery and read state. Unsupported formats such as LiteDB still offer download with a preview explanation. |
| Relaunch Android, then try Home, My Work, Notifications, settings, a board and an item | Check the saved origin, session, keyboard, touch, file picker and system Back. Host record tests cannot exercise Keystore. |

[Loopback tests](../crates/boardcraft-server/tests/loopback_board_access.rs) cover
access and committed state. Check native dialogs, signature pickers, uncommon codecs,
rotated chart labels and window behaviour directly when affected.

## Open checks

Reproduce these reports before treating them as current defects.

- **Label decoding** — rerun client decoding tests and compare returned status labels with the saved board.
- **Recurring imports** — run the job fixture against a fresh schema. Confirm it creates the required `accounts` records before scheduling.
- **Status saves** — reproduce `LegacySettings` on loopback, check the settings fixture and verify a valid save advances the revision once.
- **Release builds** — repeat cross-client edits on the same board and verify both x86_64 and arm64 APKs. A packaged APK alone leaves runtime behaviour unverified.

## Release branches and versions

1. Merge regular PRs into `develop`. To stage everything, merge `develop` into
   `release`. For a smaller release, cherry-pick selected commits onto a branch
   based on `release` and open a PR against `release`. Bring release fixes back
   to `develop`. Preserve the history of published commits.
2. Use the root [workspace version](../Cargo.toml) for all clients and the server.
   Compatibility covers client/server APIs, imports and stored data. Before 1.0,
   bump the minor for features or breaking changes and the patch for compatible
   fixes. From 1.0, bump the major for breaking changes. Document migrations.
   Tool packages have independent versions.
3. Match the separate Android workspace, manifest version name and lockfiles.
   Increase Android versionCode for each published build. Update both Windows
   `*-version.rc` files (numeric and string fields), then run `rc.exe /r <file>.rc`
   in each assets directory from a Windows SDK developer prompt. Commit both
   generated resources. CI compares the linked versions and Android metadata
   with the workspace.
4. Move shipped entries from Unreleased into a dated section such as
   `## [0.1.0] - YYYY-MM-DD`. Keep deferred changes on develop. Complete the
   checklist below on the exact release tip. Run **Rust checks** manually on
   `release` and wait for that commit to pass.
5. After owner approval, tag that commit with an annotated `vMAJOR.MINOR.PATCH`
   tag, push the tag and publish a stable GitHub Release for it. Keep the branch
   at that commit until [sync](../.github/workflows/publish-sync.yml) finishes.
   The workflow checks the tag, version, changelog and latest manual Rust checks
   run on that release commit before fast-forwarding protected `main`. Drafts and prereleases do not sync.
   Verify that main and the tag resolve to the same SHA. Investigate failures
   before retrying. Never force-push or move a published tag.

## Release verification checklist

Record the candidate commit, versions, environment and results for each step.
Leave skipped or failed checks open and link the relevant issue.

- [ ] Align root and Android versions, manifest version code and both Windows version resources. Rebuild the `.res` files.
- [ ] Run the Rust checks above and the full workspace suite with a disposable PostgreSQL database, including GPUI Kit and loopback tests.
- [ ] [Build](development.md) the server, Windows client, browser bundle and both Android APKs from the same commit. Check release settings and exclude private configuration and debug credentials.
- [ ] Test the [Windows MSI](deployment.md#windows-installer) on clean machines. Verify all three options, first sign-in, service restart after reboot, repair, upgrade and data retention across uninstall and reinstall.
- [ ] Check executable names and icons, browser title, sign-in artwork and [Android identity](../android/README.md#application-identity) in the built outputs.
- [ ] Verify first sign-in on a fresh database. Rehearse an upgrade and [restore a backup](database.md#backup-and-restore) on a disposable copy.
- [ ] Run the live workflows above on [supported platforms](../README.md#supported-platforms), including Android x86_64 and arm64. Record actual runtime coverage for each build.
- [ ] Review [known issues](troubleshooting.md#known-issues), open checks, [release notes](../CHANGELOG.md) and [distribution notices](dependencies.md#licences-and-attribution). Resolve blockers before release.
