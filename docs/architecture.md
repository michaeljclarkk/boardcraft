# Architecture

Start in [boardcraft-ui](../crates/boardcraft-ui/src) for screens and [board](../crates/board/src)
for board rules. All folders shown are under [crates/](../crates) except [android/](../android).

![Boardcraft dependency map showing the three platform shells, shared UI and client, server, PostgreSQL and shared API and core crates](images/architecture.svg)

Solid arrows show Rust dependencies. Dashed arrows show network and database traffic.

## 1. Edit the item

[Workspace](../crates/boardcraft-ui/src/workspace.rs) mounts the same
[status editor](../crates/boardcraft-ui/src/groups/status_column.rs) on every client.
Shared state owns selection, labels, validation, pending saves, errors and retry.
Visit generations discard late reads after navigation. `UiPresentation` selects
touch layout, dock visibility and Back behaviour independently of window width.

Use Kit controls first. If a gesture is missing, keep the reusable part independent
of board data and document focus, keyboard and accessible actions beside its test.
For example, [HeadingDrag](../crates/boardcraft-ui/src/heading_drag.rs) starts on
a handle after a movement threshold and resolves drops relative to the row midpoint.
Its [runnable example](../crates/boardcraft-ui/examples/heading_drag.rs) covers Escape
and starting the next drag.

## 2. Send the command

[Core](../crates/core/src/lib.rs) owns pure values and rules such as UTF-16 title
limits, reactions and typed columns. [API](../crates/api/src/lib.rs) defines wire
records, errors, pagination and realtime messages. [Client operations](../crates/boardcraft-client/src/ops.rs)
build requests and check replies once for native HTTP and browser transport.

| Shell | Platform responsibilities |
|---|---|
| [Windows](../crates/desktop/src/connected.rs) | Window, native menus, rich clipboard, draft paths and streamed account-export saves. |
| [Browser](../crates/web/src/session.rs) | GPUI WASM canvas, [IME input](../crates/web/platform/README.md), fetch and upload progress. COOP/COEP isolate the bundle. An HttpOnly cookie and exact origin select a [server-held session](../crates/boardcraft-server/src/web_session.rs). |
| [Android](../android/src/session.rs) | Activity, file access and Keystore. Preserve the encrypted record on transport failure. Forget it on rejection or acknowledged logout. |

## 3. Authorise and commit

[Account](../crates/account/src/lib.rs) owns sessions, profiles, teams and API keys.
The [server](../crates/boardcraft-server/src/access.rs) checks current access on every
protected operation, including under the board lock where required. Search, Home,
My Work and activity projections stay beside their access predicates.

HTTP, GraphQL, MCP, V2 and import callers share board operations for
[rename](../crates/board/src/history/operations.rs), [cells and status](../crates/board/src/history/cell.rs)
and [moves](../crates/board/src/history/move_item.rs). These operations check known
positive revisions, handle conflicts and no-ops, record activity, run automation and
read the final state within the caller’s transaction. Status shares the item revision.
A parent move carries its children. A retry must never apply effects twice.

The [board crate](../crates/board/src) also owns organisation, workspace membership,
import state, read receipts and notification delivery state. [Jobs](../crates/jobs/src)
owns schedules, claims, leases and retries. Scheduled posts use a savepoint for
publication. Pal conversation state and undo receipts belong to the board, while
provider settings and outbound requests stay on the server.

## 4. Refresh connected clients

The server maps outcomes to wire records, commits and only then publishes.
The shared [change feed](../crates/boardcraft-client/src/realtime.rs) resumes from
the last sequence after a disconnect. A rejected session returns to sign-in.

On a saved table, a status write reserves its row while the other rows stay editable.
Creating an item reserves its group’s entry field. Users can keep working in another
group while the draft is persisted and the server confirms the new item.
The client shows the accepted value and checks placement and totals in the background.
Bursts share a refresh of loaded pages. When the layout and row IDs still match, the
table merges changed values into the existing editors. A sort, filter or group change
can move rows, so the client stages the visible pages before replacing the layout.
Visual reports keep their cards or points visible while catching up.

The [table cache](../crates/board/src/views/query/table.rs) shares committed snapshots.
Readers release the cache lock before database work. On a miss, PostgreSQL computes
the ordered rows and their snapshot token together.

[Alert policy](../crates/boardcraft-ui/src/notification_policy.rs) decides whether
to notify the user. Verify both the [visible result and stored revision](testing.md#live-workflows).

## Production dependencies

The server projects approved [manifest contributions](plugins.md) into
navigation, item previews and automation catalogs. The shared GPUI client
renders fixed components and copies selected automation blocks into native
drafts. Saved rules use the existing transactional automation engine.

Independent Rust processes use [boardcraft-plugin](../crates/boardcraft-plugin)
and the [versioned API contracts](../crates/api/src/plugins.rs). The
[server](../crates/boardcraft-server/src/plugins.rs) checks each installation's
grant and the named account's current access. A committed rename wakes the
authorised subscriber through the realtime hub. The hint contains only a
board ID. Reading titles requires a separate authorised request.

The UI uses core types through the client’s re-exports. Frontends never import backend storage
or include another crate’s source with `#[path]`. The server may use the client
in tests and examples only.
