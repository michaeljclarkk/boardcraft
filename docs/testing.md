# Testing

[Prepare the checkout](development.md#build-the-clients-and-server) first.
Run focused checks for the change. Use the full set below for release verification.

## Rust checks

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

Database-backed tests require `BOARDCRAFT_TEST_DATABASE_URL` to name a disposable `boardcraft_test` database. Its login must be able to create a schema. Each run uses a fresh schema and drops it on success. No fallback URL is used. The helper passes that URL:

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- cargo test --locked --workspace
```

## Live workflows

Rebuild affected targets from the full working tree after the last edit. Shared UI
changes need Windows, WASM and Android builds. Confirm executable paths and start
times, restart the server with the new bundle, reload Chrome and install the new APK.
Keep all clients on one persistent development board with intended permissions enabled.

Use GPUI Kit tests for controls and Computer Use for visible results. Run the relevant
rows on each client that offers the action. Include failure feedback, preserved drafts
and retry. Record the build, action, observed result and any untested platforms.

| Try this | Check the result |
|---|---|
| Interrupt initial credential delivery, retry and change the temporary password | A single owner and Welcome board exist. No session precedes the change. Restart doesn’t reseed deleted content. |
| Open all eight Welcome views on a fresh install | The board has 35 typed columns. Kanban and Charts agree on seven items and Map shows seven locations. |
| Rename one of two identically titled items, edit a cell, change status and move the parent | Check focus and selection, then independently read the UUID, untouched peer, order, descendants, revisions, activity and automation effects. Watch the other clients update. |
| Retry a stale edit, reconnect and repeat as a viewer | Conflicts retain recoverable input. Denied writes leave stored data unchanged. Reconnect resumes without duplicate effects. |
| Filter, sort, group and save a view, then reopen it | The saved settings return. Archive and restore an item within its board. |
| Import a workbook or account export, retry and export | Check mapped values and item counts after reload. A replay must not duplicate the import. |
| Post a mention, reply, react and attach a file | Check inbox delivery and read state. Unsupported formats such as LiteDB still offer download with a preview explanation. |
| Relaunch Android, then try Home, My Work, Notifications, settings, a board and an item | Check the saved origin, session, keyboard, touch, file picker and system Back. Host record tests cannot exercise Keystore. |

[Loopback tests](../crates/boardcraft-server/tests/loopback_board_access.rs) cover
access and committed state. Check native dialogs, signature pickers, uncommon codecs,
rotated chart labels and window behaviour directly when affected.

## Open checks

These reports need reproduction before treating them as current defects.

- **Label decoding** — rerun client decoding tests and compare returned status labels with the saved board.
- **Recurring imports** — run the job fixture against a fresh schema. Confirm it creates the required `accounts` records before scheduling.
- **Status saves** — reproduce `LegacySettings` on loopback, check the settings fixture and verify a valid save advances the revision once.
- **Shared controls** — run `cargo test --locked -p boardcraft-ui` and isolate any failing interaction against the running screen.
- **Release builds** — repeat cross-client edits on the same board and verify both x86_64 and arm64 APKs. A packaged APK alone leaves runtime behaviour unverified.

For releases, align the root and Android versions, manifest version code and both
Windows version resources. Rebuild the `.res` files. Check the executable icons and
names, browser title, shared sign-in artwork and [Android identity](../android/README.md#application-identity)
in the built outputs.
