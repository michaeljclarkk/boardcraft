# Architecture and owner map

The [GPUI WebAssembly client](web-client-stack.md) is the browser UI. The JavaScript preview is historical. Host authorization, contract checks and PostgreSQL operations remain authoritative across clients.

| Boundary | Owner | Responsibility |
|---|---|---|
| Shared signed-in UI | [`Workspace`](../crates/boardcraft-ui/src/workspace.rs), [`Navigation`](../crates/boardcraft-ui/src/navigation.rs), [`Table`](../crates/boardcraft-ui/src/groups.rs) | One navigation/table/auxiliary-page state and rendering implementation on every platform. Visit generations reject stale reads; product drafts stay with the shared screen. |
| Shared editing | [Name](../crates/boardcraft-ui/src/item_name.rs), [Status](../crates/boardcraft-ui/src/groups/status_column.rs), [labels](../crates/boardcraft-ui/src/status_labels.rs), [views](../crates/boardcraft-ui/src/groups/views.rs), [automation](../crates/boardcraft-ui/src/automation.rs) | Same inputs, validation, commands, focus, pending/error/retry and draft lifetime. Mobile presentation adapts layout and touch behaviour within these controls. |
| Client adapters | [Native](../crates/boardcraft-ui/src/session/native.rs), [browser](../crates/web/src/board_transport.rs) | Existing I/O and app-private draft storage only; feed results back to the shared state owners. |
| Platform lifetime | [Windows](../crates/desktop/src/connected.rs), [browser](../crates/web/src/shell.rs), [Android](../android/src/lib.rs) | Window/activity bootstrap, resolved session, origin binding, Keystore, history, native menus/files, change-feed lifecycle and OS events. |
| Accounts and access | [Account](../crates/account/src/lib.rs), [host policy](../crates/mobile-edit-host/src/access.rs) | Resolve current account/access on every protected operation. UI permission hints never authorize a write. |
| Board operations | [Store](../crates/board/src/store.rs), [host](../crates/mobile-edit-host/src/lib.rs) | Durable rules and revisions; transactions authorize, serialize and commit before returning accepted values. |
| Browser binding | [Binding](../crates/web/src/binding.rs), [web session](../crates/mobile-edit-host/src/web_session.rs) | Exact-origin binding and HttpOnly cookie select a host-owned bearer. The same authorized operations serve the shared UI. |
| Android session storage | [Session](../android/src/session.rs), [Keystore](../android/src/session_store.rs) | Persist and restore only the exact loopback origin; revoke/forget on rejection or acknowledged logout, retain on transport failure. |
| Developer board | [Direct-store adapter](../crates/desktop/src/main.rs), [shared presentation](../crates/boardcraft-ui/src/developer_board.rs), [recovery](../crates/desktop/src/recovery.rs) | Existing local transaction/recovery rules use the same shared name control and diagnostic presentation; no second product renderer. |

The normal edit path is shared Kit UI -> transport adapter -> authorized host operation -> PostgreSQL transaction -> accepted value returned to the same retained view. No client shell owns a product screen.

## UI verification

GPUI Kit tests cover control behavior. Computer Use supplies live observations in the running client; for the web, launch the [ordinary viewer](development.md#browser-viewer) through the Rust CLI. The [host contract tests](../crates/mobile-edit-host/tests/loopback_board_access.rs) check session binding, access and committed state independently. They cannot verify focus, gestures or visible recovery. Do not add a browser/GUI driver, OCR, CDP or a substitute.

## Shared application UI

Every client mounts `boardcraft_ui::workspace::Workspace`. Its navigation, grouped table, name editor, Status cell/bulk/label editor, filters/saved views, automation wizard/history, inbox, activity, people and sharing have one retained Rust implementation in `crates/boardcraft-ui`. The direct-store developer board also uses shared presentation controls.

`UiPresentation` selects layout and touch presentation. The dock is portable and can be enabled on any host; mobile defaults do not define a separate screen. Mobile bridge behaviours become conditions and state transitions in the shared UI: search/query scope, dock visibility, frozen column geometry, focus, keyboard and Back dismissal. Platform shells adapt window/activity lifecycle, Keystore, browser binding/history, clipboard/files, native menus, change feeds and transport. They do not own product screen renderers.

`session::BoardTransport`, `automation::AutomationTransport` and `workspace::WorkspaceTransport` describe I/O. The shared native adapter uses the existing `EditClient`; the browser adapter uses the existing exact-origin web-session routes. Returned values feed the same UI state handlers. Shared screens may use domain wire records; they never own HTTP, database or account secrets.

## Custom GPUI controls

When Kit cannot reproduce a required interaction, extend GPUI in `crates/boardcraft-ui`; do not route around it. A change MUST NOT add HTML, CSS, JavaScript, React/TSX, a webview, an iframe or a DOM overlay to the wasm client, and MUST NOT keep a web-only control in `crates/web`. A native-only shortcut that leaves another client without the interaction is a missing shared control.

Put the reusable control in `crates/boardcraft-ui` as a library. Generic controls accept display values, state and events and remain independent of domain entities, database, routing, services and fixtures. Shared application screens may compose domain records through the transport boundaries above; they MUST NOT depend on a client binary. The calling client maps control events to boardcraft operations. Every control ships with a runnable synthetic example, an interaction test, documented keyboard, focus and accessibility behaviour and a note on the missing Kit capability. It MUST compile for the native targets and `wasm32-unknown-unknown`; record which targets were exercised. Controls here are kept upstream-ready: generic, domain-free and documented, so they can be shared or proposed later. An upstream contribution is not required for a feature. The register is [Shared GPUI components](gpui-components.md).
