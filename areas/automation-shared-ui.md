# Handoff: one shared automation UI

This is a handoff for the Automation engine area. It is not a new area. Read
[automation.md](automation.md) first for the implemented contract and evidence.

## Why this handoff exists

The automation screen was ported three times instead of once:

- `crates/desktop/src/automation.rs` — Windows state and render.
- `crates/web/src/automation.rs` — browser state and render.
- `android/src/automation.rs` — Android state and render.

That is a deviation from the port's single-source UI rule. The reference app's MAUI shell
effectively hosts the whole product in a WebView; boardcraft may not copy that
host mechanism. The port must prove a Rust-native UI, not a web page in a native
frame.

The target is:

- **Windows and browser are 1:1.** Same structure, controls, labels, order,
  density, states, keyboard/focus and visible result.
- **Mobile is one shared UI with a different layout.** Android uses the same
  model, labels, commands and behaviour, but stacks/full-screens the modal and
  uses touch-sized controls. It is not a second feature implementation.

## Current shipped state

Commits on `main`:

- `89df20f` — rule model, migration 19, store, executor, host routes, client,
  Windows panel/wizard, Android screen.
- `627bfdf` — Windows wizard render completion and control test.
- `84abc5d` — browser Manage/Run history/wizard panel, board integration,
  board name, web-session automation route.

Verified:

- PostgreSQL engine/replay/migration tests.
- Owner/member automation HTTP route test.
- `cargo check --workspace` and `cargo check -p boardcraft-web --tests`.
- 40 web tests; wasm32 check; Android `x86_64-linux-android` check.
- Windows panel/history GPUI control test.
- Chrome: Manage loads, Create wizard opens, trigger/action pickers work,
  notification composer works.

Not verified:

- A complete live create/save through the browser UI. The first attempt hit
  `ERR_CONNECTION_REFUSED` because the timed viewer expired mid-write. Re-run it.
- A live signed-in Windows or Android automation screen.
- Button/conversation/person/date triggers and actions (board features absent).

## Current duplication to remove

| Concern | Windows | Browser | Android |
| --- | --- | --- | --- |
| Panel model | `Editor`, `Draft`, maps in `automation.rs` | `Draft`, `Pick`, maps in `automation.rs` | its own view state |
| Render | panel/history/wizard functions | same structure, separate code | same structure, mobile layout |
| Transport | `EditClient` blocking | `crate::session` async | `EditClient` blocking |
| Draft lifetime | in-memory | in-memory | in-memory |

The two desktop/browser implementations have already drifted in wording,
picker fallbacks and control ordering. Any future change must be made once.

## Target design

### Home

Put the single implementation in `crates/boardcraft-ui`:

- `automation/model.rs` — retained presentation state and a `Layout` enum
  (`Desktop`, `Mobile`). It may depend on `gpui-kit`; it must not perform HTTP,
  database or account work.
- `automation/panel.rs` — one Manage/History render function.
- `automation/wizard.rs` — one trigger/condition/action/conditional-group and
  notification-composer render function.
- `automation/transport.rs` — a small port the clients implement.

Do not create a new crate. Keep `boardcraft-ui` presentation-only.

### Model

One shared model owns the screen state:

```rust
pub struct AutomationPanelModel {
    // board, board name, role/manageable, layout
    // tab, search, archived, expanded rows, loading/error/saving flags
    // catalog, rules, history, selected history rule
    // one retained draft, composer, notification inputs
}
```

The model exposes commands/events rather than calling a client directly:

- `LoadCatalog`, `LoadRules { archived, offset }`, `LoadHistory { rule, offset }`
- `ToggleRule { id, revision, enabled }`
- `SetArchived { id, revision, archived }`
- `SaveDraft`
- `OpenNew`, `OpenRule`, `Duplicate`, `Discard`
- `SelectHistoryRule`, `OpenItem`
- `Close`

The client applies each command through its own transport and feeds the result
back into the model. Keep the result handling in one shared function so loading,
errors, revision conflicts and draft retention behave identically.

### Transport port

Use an async trait or an injected closure set, for example:

```rust
#[async_trait] // only if the workspace already allows it; otherwise plain async fn generics
pub trait AutomationTransport {
    async fn catalog(&self, board: Uuid) -> Result<AutomationCatalog, EditError>;
    async fn rules(&self, board: Uuid, archived: bool, offset: i64)
        -> Result<Vec<AutomationRule>, EditError>;
    async fn history(&self, board: Uuid, rule: Option<&str>, offset: i64)
        -> Result<AutomationHistory, EditError>;
    async fn save(&self, board: Uuid, input: &SaveAutomationRule)
        -> Result<AutomationRule, EditError>;
    async fn set_enabled(&self, board: Uuid, id: &str, revision: i64, enabled: bool)
        -> Result<AutomationRule, EditError>;
    async fn set_archived(&self, board: Uuid, id: &str, revision: i64, archived: bool)
        -> Result<AutomationRule, EditError>;
}
```

If the trait introduces a dependency problem, pass a `Rc<dyn ...>` of
cancellable future factories. Do not add an HTTP dependency to
`boardcraft-ui`.

The clients keep ownership of the `EditClient`/`session::*` calls and the
background executor.

### Layout

- `Layout::Desktop` is used by **both** Windows and browser. Same modal size,
  tabs, toolbar, rule cards, details and wizard order. Any visual change must
  land here once.
- `Layout::Mobile` is used by Android. Full-screen, stacked form rows, larger
  touch targets, Back dismisses wizard then panel, keyboard-safe scrolling.
  Same labels, data, validation, commands and failure copy.

### Platform-only responsibilities

- Windows: window focus/open, overlay host, `BOARDCRAFT_SESSION_*` transport.
- Browser: same-origin `/web/api` transport, local draft storage if the source
  uses it, board name from the navigation list.
- Android: activity/Back/keyboard lifecycle, mobile layout selection.
- Host: automation catalog/rules/history routes, owner/member rules, executor.

## Migration order

One screen at a time, with a commit per verified step:

1. **Extract the shared model only.** Move tab/search/archive/draft/save/error
   state into `boardcraft-ui`; adapt Windows to it first. Keep Windows rendering
   its existing view until the model is proven. No browser/Android change yet.
2. **Extract the Manage and Run history renders.** Windows switches to the
   shared render and must match the previous screen 1:1. Add `boardcraft-ui`
   GPUI tests for search, archived toggle, enable/archive, history filter,
   paging and error/retry.
3. **Extract the wizard and composer.** Windows switches. Verify trigger kinds,
   conditions, actions, groups, enable, save/update and draft retention.
4. **Switch browser to the same model and renders.** Keep only the web
   transport adapter and board integration. Compare Windows and Chrome live at
   the same window size; there must be no layout fork.
5. **Switch Android to the same model and renders with `Layout::Mobile`.**
   Keep only the Android transport/lifecycle adapter. Verify Back dismissal,
   keyboard, scrolling and touch sizes on the emulator.
6. **Delete the per-client automation state/render code.** Leave only adapters
   and event wiring. Search for duplicate `AutomationPanel`, `Draft`, picker
   and rule-sentence code; only `boardcraft-ui` may own them.

Do not attempt all five at once. If a step changes the model contract, restart
the client ports from the new contract.

## Acceptance

- Windows and browser show the same automation panel and wizard at the same
  window size: same heading, tabs, controls, labels, order, spacing, density,
  emphasis, loading/empty/error states, keyboard and focus.
- The complete journey is observed in both:
  Manage → Create → trigger/condition/action → notification → save → rule card →
  enable/disable → edit/duplicate → archive/restore → View runs → history filter.
- Rename/status/group/create runs appear in history with the same snapshots.
- Saving a stale revision keeps the draft and shows the same conflict copy.
- Escape closes the composer, then the wizard, then the panel; focus returns to
  **Automate**.
- Android uses the mobile layout but the same labels, commands and results;
  Back follows the same dismissal order.
- One implementation lives in `boardcraft-ui`; per-client files contain only
  transport and platform lifecycle code.
- No WebView, iframe, JS/TS renderer, browser driver, accessibility mirror, new
  crate or new dependency is added.

## Verification commands

```powershell
$env:Path = "E:\Reference\cargo\bin;E:\Reference\pgsql\bin;$env:Path"
$env:CARGO_HOME = "E:\Reference\cargo"
$env:RUSTUP_HOME = "E:\Reference\rustup"
cargo check --locked --workspace
cargo test --locked -p boardcraft-web
cargo +nightly-2026-10-31 check --locked -p boardcraft-web --target wasm32-unknown-unknown
cargo check --manifest-path android/Cargo.toml --target x86_64-linux-android
cargo run --locked --manifest-path tools/Cargo.toml -- viewer --for-seconds 600
```

Use Computer Use on the viewer for the browser journey and a native window or
the existing GPUI tests for Windows. Do not build a new test harness.

## Known gaps to keep visible

- Button-clicked, conversation/mention/reaction and people/date triggers/actions
  cannot run until those board features are ported.
- Dependency tracking for removed columns/groups is not implemented.
- The browser save was not observed end to end before this handoff; the viewer
  expired during the first attempt.
- Android runs were not observed on a device.
