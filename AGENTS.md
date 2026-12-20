# Working on Boardcraft

The Owner’s conversation instructions take precedence. Ask before publishing, deploying,
using secrets, spending, force-pushing, deleting branches, merging, making licence decisions
or taking other actions a commit cannot undo. Ask the Owner when scope is unclear.

## Build the product

- Write Rust. Follow the [crate boundaries](docs/architecture.md). Keep one shared UI in
  `crates/boardcraft-ui` for Windows, browser and Android. Consolidate duplication on the
  screen you touch. Connect every affected client in the same change.
- Share drafts, validation, commands, labels, density, order, emphasis, focus, input,
  loading, error and recovery behaviour. Use explicit presentation options for layout
  and compile-time conditions for unavailable OS facilities. A narrow browser stays desktop.
- Keep mobile Home, Chats, My Work, Notifications, item presentation, native board controls,
  tab bar and screen-driven dock in the shared crate. Shells own only bootstrap, OS
  integration and transport. Keep the GPUI WASM shell. No JS, TS, HTML, CSS, Electron,
  Tauri, webviews or other view layer.
- Don’t build or restore an orchestrator, queue, work item, runner, handoff, agent dispatcher,
  unused auth or infrastructure, unnecessary crates, dependencies, layers or documents.
  Avoid unrelated refactors, test suites, tooling and cleanup.

## Verify and commit

1. [Build and run](docs/development.md) from the full working tree after the last relevant
   edit. Keep affected clients and server running together with all intended features and
   permissions. Confirm they use those outputs. Use the dedicated Android emulator.
2. [Test](docs/testing.md) the rules and GPUI Kit controls. Inspect the workflow with
   Computer Use on Windows, Chrome and Android. Fix inconsistencies. Report anything
   you couldn’t see. Never build, restore or keep browser or GUI drivers, CDP, OCR,
   accessibility or DOM mirrors, UI harnesses or test infrastructure.
3. Follow [Cargo disk cleanup](docs/development.md#cargo-disk-cleanup). Remove idle
   superseded builds, temporary targets, scratch captures and scratch emulators this session.
4. Update the relevant [guide](README.md#documentation). Run focused checks before a
   focused commit (`feat`, `fix`, `docs` or `chore`). If main moved, use `git pull --rebase`.
   Never force-push.
