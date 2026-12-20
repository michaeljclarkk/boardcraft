# Working on Boardcraft

Boardcraft is a shared workspace for teams to track work on boards. Its rules, storage and user
interface are written in Rust, and the same application UI runs on Windows, the browser and Android.

The work is product development: write Rust, run it, and test the UI with Computer Use and GPUI Kit
tests.

## The shared UI

There is one shared application UI for Windows, browser and Android in `crates/boardcraft-ui`:
screens, retained drafts, validation, commands, loading/error/retry states, labels and interaction
behaviour. Every client uses it.

Platform differences are conditions within that shared UI, and some screens belong to one platform
only. Mobile has its own screens — Home (Rise and shine), Chats (Pal), My Work, Notifications, the
item screen, the board with its native top controls, the floating tab bar and the screen-driven dock.
Build each screen once in `crates/boardcraft-ui` and present it through the mobile presentation.
Windows and the browser present the desktop layout from the same shared components and never show
intentionally mobile screens, tab bars or docks. Board screens keep their mobile conditions inside
the same shared implementation. Use compile-time conditions for unavailable OS facilities and
explicit presentation options for layout and visibility. Do not equate a narrow browser window with
Android.

Client shells own only bootstrap, OS integration and transport adapters (window/activity lifecycle,
Keystore, browser session binding, clipboard/files and native menus). They must not implement a
second version of a product screen. New UI lands in the shared crate first and is connected to every
platform that shows it in the same change.

## Development loop

1. Understand the requested scope and completion target. Related screens and workflows can be
   implemented and verified together.
2. Implement the rules and the shared UI in Rust.
3. Build and run the application. Look at it, and fix what is wrong or inconsistent.
4. Verify the workflows that changed. Use Computer Use on native windows and Chrome, and GPUI Kit
   tests for control behaviour.
5. Update the documentation that describes the changed behaviour.

Keep the platforms you are changing running together while you work. `cargo check` does not produce
a runnable application: after the last relevant edit, rebuild the affected targets and confirm the
running clients and server use those outputs. Record any platform that could not be verified.

## Product quality

- **Workflow completeness:** the same action, inputs, result, failure and recovery everywhere the
  workflow is offered.
- **UI consistency:** the same structure, controls, labels and order, density, emphasis, states,
  keyboard/focus, pointer/touch and visible result.
- **100% Rust.** No JavaScript, TypeScript, HTML, CSS, Electron, Tauri, webview or second view layer.
  Keep the GPUI wasm shell.
- **One UI source.** No desktop/browser/Android copies of the same screen, draft state or interaction
  handlers. A platform-specific filename or module must be an OS/transport adapter, not an
  independent renderer. Consolidate duplication when touching a screen.

Compare against the running application, not just tests. A passing test does not close a screen. If
a visual check cannot run, say what you could not see.

## Verification and housekeeping

- Build and verify the full product from the current working tree, including uncommitted changes.
  Keep every implemented feature enabled for its intended platform and account permissions.
- Rust tests: focused checks for the rules you touched. Do not build test infrastructure.
- Reuse Cargo build directories. Check free space before large builds and review disk growth at the
  end of the session. Build only the profiles you need for verification. Follow the [Cargo disk
  cleanup guidance](docs/development.md#cargo-disk-cleanup) for obsolete output and stale incremental
  caches. Never interrupt an active build or clear its files to reclaim space.
- Build output is disposable, never an archive. Delete superseded build artefacts, temporary
  `CARGO_TARGET_DIR` variants, `target-*` directories, screenshots and scratch emulators in the same
  session that created them once they are idle.
- Android development uses the project's dedicated emulator as described in
  [docs/development.md](docs/development.md).

## Authority

1. The Owner owns the project and talks to you directly. Conversation instructions are authoritative.
2. Ask before anything a commit cannot undo: publishing, deploying, secrets, spending, force-push,
   deleting branches, merging, licence decisions.

## Commits

Commit focused changes with a message that summarises them, for example under `feat`, `fix`, `docs`
or `chore`. Run the focused checks before committing. If `main` moved, `git pull --rebase`; never
force-push.

## Never

Do not build, restore or keep any of these, even "temporarily":

- a browser/GUI driver, CDP, OCR, accessibility mirror, DOM mirror or UI harness;
- an orchestrator, queue, work item, runner, handoff or agent dispatcher;
- auth, sessions, accounts, deployment or server infrastructure the current workflows do not use;
- a new crate, dependency, abstraction, layer or document the current workflows cannot be built
  without;
- a refactor, test suite, tooling detour or "cleanup" unrelated to the current scope.

If you are unsure whether something is part of the task, ask the Owner.

## Layout

Crates live in `crates/`, lowest layer first:

| Crate | Responsibility |
|---|---|
| `core` | Pure IDs, values, limits and validation shared by every target; no UI, database, network or OS dependencies |
| `api` | Serialisable wire records, commands, errors, pagination and realtime messages shared by clients and the server |
| `account` | Sessions: sign in, resolve, revoke |
| `jobs` | Durable queue, schedules, claims, leases and retries |
| `board` | Board rules, persistent operations, the PostgreSQL store and its migrations |
| `boardcraft-client` | Shared GraphQL request construction, decoding and native transport; re-exports the wire and core surface the shared UI uses |
| `boardcraft-ui` | The one shared application UI: screens, presentation state, interactions, controls and conditional platform presentation |
| `boardcraft-server` | Authorised endpoint adapters, access policy, transaction coordination, realtime publication and browser client assets |
| `web` | Rust/WASM bootstrap, browser session/transport and browser OS adapters for the shared UI |
| `desktop` | Windows bootstrap, transport, native menus/files/window adapters for the shared UI |

Production dependency directions are `client -> api -> core`, `ui -> client`/`core`, `board -> core`,
and `server -> api`/`board`/`account`/`jobs`. The server must not depend on the client or UI in
normal dependencies; frontend crates must not pull in backend storage or another crate's source
through `#[path]`. Board-owned persistent operations stay in `board`, with access checks, protocol
translation and commit/publication ownership in the server.

`android/` is a separate workspace. `docs/` holds the shared documents. `tools/` only prepares,
builds and runs the app.

## Documentation

- [docs/architecture.md](docs/architecture.md) — how the shared UI, shells, transports and storage fit
  together.
- [docs/development.md](docs/development.md) — build, run and verification commands.
- [docs/workflows.md](docs/workflows.md) — verified workflows and their known gaps.
- [docs/gaps.md](docs/gaps.md) — known missing or unverified behaviour.
- [docs/roadmap.md](docs/roadmap.md) — current priorities.

Keep useful knowledge in these documents; do not rely on chat-only memory.
