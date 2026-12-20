# Architecture and owner map

The [GPUI WebAssembly client](web-client-stack.md) is the browser UI. Host authorization, contract checks and PostgreSQL operations remain authoritative across clients.

## Crate boundaries

| Layer | Crates | Owns |
|---|---|---|
| Shared foundations | `boardcraft-core`, `boardcraft-api` | Pure IDs, values, limits and validation; serialisable wire contracts, commands, errors, pagination and realtime messages |
| Shared frontend | `boardcraft-client`, `boardcraft-ui` | Request construction, decoding and native transport; screens, drafts, interactions, feedback and recovery |
| Backend | `boardcraft-server`, `boardcraft-board`, `boardcraft-account`, `boardcraft-jobs` | Access and endpoint adapters; persistent board operations; identity and sessions; durable scheduling and retries |

Production edges are `client -> api -> core`, `ui -> client`/`core`, `board -> core`, and
`server -> api`/`board`/`account`/`jobs`. The server uses the client only from tests/examples.
Frontend crates import wire values through `boardcraft-client`; they do not include backend source
with `#[path]`.

| Boundary | Owner | Responsibility |
|---|---|---|
| Shared signed-in UI | [`Workspace`](../crates/boardcraft-ui/src/workspace.rs), [`Navigation`](../crates/boardcraft-ui/src/navigation.rs), [`Table`](../crates/boardcraft-ui/src/groups.rs) | One navigation/table/auxiliary-page state and rendering implementation on every platform. Visit generations reject stale reads; product drafts stay with the shared screen. |
| Shared editing | [Name](../crates/boardcraft-ui/src/item_name.rs), [Status](../crates/boardcraft-ui/src/groups/status_column.rs), [labels](../crates/boardcraft-ui/src/status_labels.rs), [views](../crates/boardcraft-ui/src/groups/views.rs), [automation](../crates/boardcraft-ui/src/automation.rs) | Same inputs, validation, commands, focus, pending/error/retry and draft lifetime. Mobile presentation adapts layout and touch behaviour within these controls. |
| Shared rules and wire contracts | [Core](../crates/core/src/lib.rs), [API](../crates/api/src/lib.rs) | Reaction catalogue and membership, UTF-16 title/post limits, upload and pagination limits, pure validation; JSON wire records, commands, error codes and realtime payloads. |
| Client adapters | [Shared operations](../crates/boardcraft-client/src/ops.rs), [native transport](../crates/boardcraft-client/src/lib.rs), [browser I/O](../crates/web/src/session.rs), [native session](../crates/boardcraft-ui/src/session/native.rs) | `boardcraft-client::ops` owns every operation's method/path/body construction and reply guard once; native `EditClient` and the browser adapter only carry that request over their own I/O. The browser keeps same-origin binding/cookies/fetch/XHR upload progress; the native adapter keeps the GPUI executor bridge and app-private draft filesystem I/O. |
| Platform lifetime and OS services | [Windows](../crates/desktop/src/connected.rs), [browser](../crates/web/src/shell.rs), [Android](../android/src/lib.rs) | Window/activity bootstrap, resolved session, origin binding, Keystore, history, native menus/files and OS events. Desktop owns Windows rich clipboard, file saver/account-export save flow and Windows draft paths ([clipboard](../crates/desktop/src/clipboard.rs), [file saver](../crates/desktop/src/file_saver.rs), [draft paths](../crates/desktop/src/draft_paths.rs)); shared UI supplies the clipboard/file-saver capability hooks. Shells own the worker thread, stop signal, visibility hook and OS posting. |
| Change feed and push alerts | [client realtime](../crates/boardcraft-client/src/realtime.rs), [notification policy](../crates/boardcraft-ui/src/notification_policy.rs) | One reconnect/resume policy (`follow_changes`/`Reconnect`) and one alert-eligibility policy shared by the workspace and native feed workers. |
| Accounts and access | [Account](../crates/account/src/lib.rs), [host policy](../crates/boardcraft-server/src/access.rs) | Resolve current account/access on every protected operation. UI permission hints never authorize a write. Account owns user records: profiles, regional/time-off/working status, notification preferences, account defaults/name, themes, personal API keys, sessions, admin directory/user writes, teams and requests ([profile](../crates/account/src/profile.rs), [settings](../crates/account/src/settings.rs), [api keys](../crates/account/src/api_keys.rs), [directory](../crates/account/src/directory.rs), [teams](../crates/account/src/teams.rs)). The server keeps access policy, encryption/protection setup, password hashing/token transport and wire mapping. |
| Board operations | [Item commands](../crates/board/src/history/operations.rs), [cell writes](../crates/board/src/history/cell.rs), [group moves](../crates/board/src/history/move_item.rs), [organization](../crates/board/src/organization.rs), [notifications](../crates/board/src/notifications.rs), [scheduled updates](../crates/board/src/scheduled_updates.rs), [workspace chat](../crates/board/src/workspace_chat.rs), [workspaces](../crates/board/src/workspaces.rs), [preferences](../crates/board/src/preferences.rs), [Store](../crates/board/src/store.rs), [host](../crates/boardcraft-server/src/lib.rs) | Durable rules, revisions and feature SQL; the host authorizes, serializes, commits and publishes only after commit. `history::rename_item`, `history::save_cell`/`save_extracted_cell`/`save_status_cell` and `history::move_item` own the in-transaction sequence: known-positive revision checks, no-op semantics, activity, automation evaluation and the post-effect read. `organization::*` owns board metadata revisions, structure history, ownership grants and creation/duplication. `notifications` owns delivery claiming, inbox materialization, read state and email-status transitions. `pal` owns chat/turn/message persistence, undo-receipt state, claiming, fencing and context reads; provider HTTP, settings and sweep wiring stay server-side. `workspace_chat` owns message send/replay/tombstone and pages; `store::conversations::receipts` owns post read receipts; `scheduled_updates` owns scheduled posts, retries and the publish savepoint; `workspaces` owns workspace metadata/membership; `preferences` owns favorites and visits; `store::item_import` owns spreadsheet/account-export import state. The server passes authorization callbacks under the board lock and maps their outcomes to wire errors. HTTP, GraphQL, MCP, V2 and import map their inputs and outcomes at the server boundary. |
| Browser binding | [Binding](../crates/web/src/binding.rs), [web session](../crates/boardcraft-server/src/web_session.rs) | Exact-origin binding and HttpOnly cookie select a host-owned bearer. The same authorized operations serve the shared UI. |
| Android session storage | [Session](../android/src/session.rs), [Keystore](../android/src/session_store.rs) | Persist and restore only the exact loopback origin; revoke/forget on rejection or acknowledged logout, retain on transport failure. |

The normal edit path is shared Kit UI -> transport adapter -> authorized host operation -> PostgreSQL transaction -> accepted value returned to the same retained view. No client shell owns a product screen.

## Rule and operation trace

These tables trace shared rules and persistent operations from their entry points to the
definition that owns them. An adapter may validate early for immediate feedback; the server
still enforces access and the owning crate enforces the rule again against stored state. The
named tests pin the accepted, rejected, conflicting and compatibility behaviour. Add a row and
a focused test whenever a rule moves or a new caller is introduced. The per-workflow, running
product checks live in [workflows.md](workflows.md); the [verification standard](workflows.md#verification-standard)
explains why a passing test is not a substitute for the shared control.

### Shared rules

| Rule | Owning definition | Consumers | Focused evidence |
| --- | --- | --- | --- |
| Item title trimming, UTF-16 length and interactive editability | [`boardcraft_core::interactive_title`](../crates/core/src/title.rs) and `RenameError` | shared item-name editor, server rename adapters, board rename | `title.rs::titles_count_utf16_code_units_after_trimming`; board `rename_command_*` and `board_edit.rs` rename tests; server `viewer_reads_but_cannot_rename` |
| Reaction catalogue and membership | [`boardcraft_core::reactions`](../crates/core/src/reactions.rs) | update composer, server post reactions | `reactions.rs::catalogue_stays_in_palette_order`, `adding_uses_the_catalogue_but_removal_also_accepts_legacy_ids` |
| Upload, post and pagination limits | [`boardcraft_core::limits`](../crates/core/src/limits.rs) and the checked page/value types in [`boardcraft-api`](../crates/api/src/lib.rs) | shared controls for early feedback, server enforcement, board store | `limits.rs::upload_and_post_limits_match_the_existing_units_and_boundaries`; API `files.rs`, `conversations.rs`, `archive.rs` page/limit tests |
| Typed column values and accepted snapshots | `boardcraft_core::columns` validators and the checked wire snapshots in [`boardcraft-api`](../crates/api/src/columns.rs) | shared column editors/drafts, server adapters, board store | core `columns.rs` validation tests (`rating_stars_and_snapshots_share_exact_canonical_range_validation`, `link_snapshots_validate_utf16_and_dotnet_whitespace_without_url_policy`, `hour_payload_*`, `column_state_wire_*`); API `columns.rs` round-trip tests |
| Profile title and account e-mail validation | checked API settings records ([`boardcraft-api`](../crates/api/src/settings.rs)) | shared settings, server account/profile adapters | `settings.rs::profile_title_trims_and_counts_utf16_before_saving`, `save_input_is_built_from_the_accepted_revision`; server `settings.rs::email_accepts_one_bare_address_and_clears_empty`, `email_rejects_display_names_lists_and_incomplete_domains` |
| Scheduled update input and page validation | [`boardcraft-api::scheduled`](../crates/api/src/scheduled.rs) | shared scheduled-update editor, server adapter, board scheduled-update operations | `scheduled.rs::scheduled_pages_and_inputs_validate_and_states_are_lowercase`; board scheduled-update tests |
| Known-positive item revision, no-op and conflict semantics | board history stores ([`history/cell.rs`](../crates/board/src/history/cell.rs), [`history/operations.rs`](../crates/board/src/history/operations.rs), [`history/move_item.rs`](../crates/board/src/history/move_item.rs)) | every cell/rename/move caller below | board `*_command_*`, `status_shares_item_revision_*`, `move_command_*`; server `typed_number_scale_only_ack_differs_from_durable_read_and_drives_effects_once_per_revision`, `web_selection_move_is_atomic_and_replay_safe` |

### Persistent operations

| Operation | Definition (owner) | Callers traced | Focused evidence |
| --- | --- | --- | --- |
| Rename an item | [`history::rename_item`](../crates/board/src/history/operations.rs) | HTTP main-table rename (`server/src/lib.rs` `Action::Rename`); GraphQL item rename and board-log undo (`server/src/graphql.rs`); MCP `save_item` rename (`server/src/mcp/writes.rs`); V2 column input rename (`server/src/v2/columns/input.rs`); item-import mapping (`board/src/store/item_import/mapping.rs`) | board `rename_command_applies_automation_once_and_returns_final_item`, `rename_command_leaves_rollback_to_the_caller`, `board_edit.rs::rename_changes_only_the_selected_item_and_preserves_order`; server `web_selected_rename_requires_current_access`, `item_activity_only_commits_with_a_changed_rename`, `item_activity_only_undoes_owned_unmodified_pal_receipts` |
| Save a typed cell, extraction or status | [`history::save_cell`/`save_extracted_cell`/`save_status_cell`](../crates/board/src/history/cell.rs) | HTTP typed cell/extraction routes (`server/src/column_cells.rs`), legacy status route (`server/src/columns.rs`), V2 column input, MCP cell/item writes, My Work creation flag (`server/src/my_work.rs`), import mapping (`board/src/store/item_import/mapping.rs`) | board `cell_command_settles_automation_with_original_to_final_activity`, `status_shares_item_revision_and_commits_captured_history_atomically`; server `typed_text_column_create_edit_clear_reopen_and_atomic_failures`, `status_cell_known_revision_clear_history_and_recovery`, `extraction_suggests_without_writing_and_requires_current_revisions_to_save`, `item_import_keeps_private_uploads_and_replays_a_browser_apply_receipt` |
| Move an item between groups | [`history::move_item`](../crates/board/src/history/move_item.rs) | HTTP main-table Move (`server/src/lib.rs`); MCP `save_item` group change (`server/src/mcp/writes.rs`) | board `move_command_settles_automation_with_group_history_and_rolls_back`, `parent_move_carries_direct_children_and_retries_without_double_bumping`; server `same_board_parent_move_cascades_descendants_for_the_row_menu`, `web_move_checks_group_revision_and_order` |
| Board organization metadata, history, duplication and creation | [`organization`](../crates/board/src/organization.rs) | HTTP board-organization route (`server/src/board_organization.rs`); workspace board creation (`server/src/workspaces.rs`) | board `board_organization_metadata_owns_revision_history_and_rollback`, `board_organization_duplicate_and_create_own_metadata_rows`; server `board_organization_round_trips_revisions_and_recovery`, `new_board_creates_one_visible_structure_when_the_save_is_retried`, `workspace_lifecycle_retains_boards_and_checks_access` |
| Notification delivery, inbox materialization, read state and e-mail status | [`notifications`](../crates/board/src/notifications.rs) | delivery worker (`server/src/notification_delivery.rs`), GraphQL notification retry/read (`server/src/graphql_notifications.rs`), HTTP inbox routes (`server/src/notifications.rs`) | board `tests/notifications_delivery.rs` (materialization, retry scope, read-at compare-and-set, relay e-mail status, interrupted reset); server `notification_delivery` and GraphQL notification loopbacks |
| Pal chat, turn, message, claim, context and undo-receipt state | [`pal`](../crates/board/src/pal.rs) | GraphQL start/read turn and chat and board-log undo (`server/src/graphql.rs`), Pal worker sweep/run (`server/src/job_workers.rs` → `server/src/pal.rs`) | board `tests/pal_state.rs` (idempotent start, owner scope, fencing, rollback, interrupted sweep, context budgets), `tests/pal_undo_receipts.rs` (ownership, running turn, competing receipt, rollback, mark undone); server `pal::tests`, `item_activity_only_undoes_owned_unmodified_pal_receipts` |
| Scheduled updates | [`scheduled_updates`](../crates/board/src/scheduled_updates.rs) | conversation scheduled routes (`server/src/conversations.rs`), legacy GraphQL schedule (`server/src/graphql.rs`), publish job (`server/src/job_workers.rs`); the server module is now only a wire/input adapter | board `tests/scheduled_updates.rs` (idempotent replay/conflict, rich validation and savepoint, revisions/parent/attachment rules, cancel/retry/edit/publish-now, due/failed publishing and replay); server `scheduled_update_management_list_visibility_conflicts_and_rich_publish`, `scheduled_attachment_survives_edit_retry_and_publishes_real_file`, `scheduled_publish_reuses_conversation_side_effects_and_current_mentions` |
| Workspace chat messages and post read receipts | [`workspace_chat`](../crates/board/src/workspace_chat.rs), [`store::conversations::receipts`](../crates/board/src/store/conversations/receipts.rs) | GraphQL workspace chats/send/delete and `postSeen` (`server/src/graphql.rs`); workspace visibility/locks stay in the server adapter | board `tests/workspace_chat_and_post_seen.rs` (send/replay/conflict/tombstone, paging/ordering/latest truncation, read-receipt idempotency/rollback/reader paging); server `workspace_chat_transport_permissions_retry_paging_and_reload` |
| Account records: profile, settings, themes, API keys, directory and teams | [`account`](../crates/account/src/lib.rs) (`profile`, `settings`, `theme`, `api_keys`, `directory`, `teams`) | GraphQL personal/profile/account routes (`server/src/graphql_personal.rs`, `graphql_accounts.rs`), HTTP settings/theme routes (`server/src/settings.rs`, `theme.rs`), API-key actor resolution (`server/src/api_keys.rs`), directory/team/workspace-admin routes (`server/src/teams.rs`) | account `tests/personal_account.rs`, `tests/directory_teams.rs`, `tests/account_session.rs`; server `accounts_sharing_permissions_and_personal_key_lifecycle`, `team_directory_rechecks_roles_revisions_membership_and_restart`, `one_server_accepts_browser_and_native_logins_for_the_same_board` |
| Spreadsheet and account-export import state | [`store::item_import`](../crates/board/src/store/item_import.rs), [`store::item_import::account`](../crates/board/src/store/item_import/account.rs) | HTTP/GraphQL import routes and validation (`server/src/item_import.rs`, `server/src/graphql.rs`), import worker (`server/src/job_workers.rs`) | board `tests/account_import_state.rs` and existing `postgres_board.rs` item-import tests; server `item_import_keeps_private_uploads_and_replays_a_browser_apply_receipt`, `item_import_adds_and_updates_in_an_existing_group_beyond_the_legacy_grid_limit`, `account_zip_inbox_publishes_only_complete_owner_uploads` |
| Workspace administration, home preferences, board ownership and first installation | [`workspaces`](../crates/board/src/workspaces.rs), [`preferences`](../crates/board/src/preferences.rs), [`welcome`](../crates/board/src/welcome.rs), [`organization::grant_board_owner`](../crates/board/src/organization.rs) | workspace routes (`server/src/teams.rs`), home favorites/visits (`server/src/home.rs`), board ownership grant (`server/src/graphql_accounts.rs`, `server/src/access.rs`), `Host::initialize` (`server/src/lib.rs`) | board `tests/board_workspaces.rs`, `tests/board_preferences.rs`, `tests/board_ownership.rs`, server `first_install_retries_atomically_and_requires_a_new_password`, `workspace_lifecycle_retains_boards_and_checks_access`, `workspace_membership_changes_refresh_list_and_access`, `accounts_sharing_permissions_and_personal_key_lifecycle`, `workspace_details_apply_current_visibility_and_favorites_to_native_and_browser_reads` |
| Change-feed reconnect/resume and pushed-alert eligibility | [`realtime::follow_changes`/`Reconnect`](../crates/boardcraft-client/src/realtime.rs) and [`notification_policy::should_alert`](../crates/boardcraft-ui/src/notification_policy.rs) | Windows change feed (`desktop/src/connected.rs`), Android change feed (`android/src/realtime.rs`), workspace inbox (`boardcraft-ui/src/workspace.rs`) | boardcraft-client reconnect unit tests (resume-from-sequence, one-second retry, rejected session sign-in); boardcraft-ui `notification_policy` tests (visibility, eligibility, alert rows) |
| Authorized board access | [`access`](../crates/boardcraft-server/src/access.rs) and the account session resolver ([`boardcraft-account`](../crates/account/src/lib.rs)) | every protected HTTP/GraphQL/MCP/V2 route | server `viewer_reads_but_cannot_rename`, `selected_board_read_checks_current_membership`, `workspace_membership_changes_refresh_list_and_access`, account session tests |

The board owns the in-transaction sequence and its stored-state rules; the server owns caller
authorization, protocol/wire mapping, transaction commit, realtime publication and external
delivery. Feature reads that combine that authorization result with a wire projection stay with
the endpoint adapter; persistent writes and the rules judged on them stay in the owning crate.

### Deliberately adapter-owned projections and helpers

These server queries are read-only projections of an authorized operation, not a second owner of
persistent state. They stay next to the endpoint because they embed access-policy predicates or
wire shapes:

- [`access.rs`](../crates/boardcraft-server/src/access.rs) visibility, membership, lock and
  legacy-policy queries, including the shared `board_visible`/`workspace_visible` SQL predicates
  that other projections compose.
- Home, My Work, activity, search and notification-list read projections that join authorized
  visibility with response fields; their persistent writes belong to `board`, `account` or
  `notifications` as traced above. The board-log and activity projections in
  [`activity.rs`](../crates/boardcraft-server/src/activity.rs),
  [`graphql_activity.rs`](../crates/boardcraft-server/src/graphql_activity.rs) and
  [`graphql.rs`](../crates/boardcraft-server/src/graphql.rs) join Pal receipt state and board
  activity for display but do not own Pal writes; the Pal state itself is in
  [`board::pal`](../crates/board/src/pal.rs).
- The workspace visibility/latest-channel listing and `lock_chat` lock in
  [`graphql.rs`](../crates/boardcraft-server/src/graphql.rs); the message rows and mutations are
  `workspace_chat` state.
- Admin usage/cleanup/recovery inventories in
  [`graphql_accounts.rs`](../crates/boardcraft-server/src/graphql_accounts.rs) that aggregate
  board, workspace and account rows for the admin wire response.
- Pal provider settings HTTP and stored provider settings in
  [`graphql_pal_settings.rs`](../crates/boardcraft-server/src/graphql_pal_settings.rs): the
  architecture keeps provider HTTP, settings and sweep wiring server-side while `pal` owns
  conversation state.
- V2 API identity and cursor rows in [`v2.rs`](../crates/boardcraft-server/src/v2.rs), which are
  protocol adapter state for the V2 wire surface, not board content.

Board's lower-level row writers (`store::save_cell`, `store::current_cell`,
`store::move_group_item_with_previous`, `columns::set_status*` and `history::set_status`) remain
public to the board crate's own in-crate producers (form submission, Monday import, import
mapping, history) and its focused tests. They are composition helpers inside the owning crate;
server production calls only the settled `history::*` and `organization::*` operations. The
unused `store::move_group_item` wrapper was removed.

### Shared request construction and platform adapters

[`boardcraft-client::ops`](../crates/boardcraft-client/src/ops.rs) constructs every product
operation request (method, path, JSON body and pre-send validation) and the reply guards shared
by the native [`EditClient`](../crates/boardcraft-client/src/lib.rs) and the
[browser adapter](../crates/web/src/session.rs). The browser keeps fetch/XHR, same-origin
binding and credentials, upload progress and binary stream limits; native keeps the blocking
HTTP transport. The native [`NativeSessionTransport`](../crates/boardcraft-ui/src/session/native.rs)
keeps the GPUI executor bridge and app-private draft filesystem I/O, while draft key grammar and
file-name rules live once in [`session::draft`](../crates/boardcraft-ui/src/session/draft.rs).

OS services are installed by the shells through explicit capability hooks: the Windows rich
clipboard and desktop file saver/account-export save flow live in `crates/desktop`; the legacy
draft directory layout is supplied by desktop or Android. Unavoidable platform differences are
documented beside the code: the Windows-only streamed account-export save, Android's
one-activity presentation and file privacy mode, and each shell's filtered file picker that
falls back to the shared GPUI Kit path prompt. Shared UI keeps the capability decision, user
feedback, validation and draft lifetime.

## UI verification

GPUI Kit tests cover control behavior. Computer Use supplies live observations in the running client; for the web, run [boardcraft-server](development.md#persistent-application-development-loop) and open the served application. The [host contract tests](../crates/boardcraft-server/tests/loopback_board_access.rs) check session binding, access and committed state independently. They cannot verify focus, gestures or visible recovery. Do not add a browser/GUI driver, OCR, CDP or a substitute.

## Shared application UI

Every client mounts `boardcraft_ui::workspace::Workspace`. Its navigation, grouped table, name editor, Status cell/bulk/label editor, filters/saved views, automation wizard/history, inbox, activity, people and sharing have one retained Rust implementation in `crates/boardcraft-ui`.

`UiPresentation` selects layout and touch presentation. The dock is portable and can be enabled on any host; mobile defaults do not define a separate screen. Mobile bridge behaviours become conditions and state transitions in the shared UI: search/query scope, dock visibility, frozen column geometry, focus, keyboard and Back dismissal. Platform shells adapt window/activity lifecycle, Keystore, browser binding/history, clipboard/files, native menus, change feeds and transport. They do not own product screen renderers.

`session::BoardTransport`, `automation::AutomationTransport` and `workspace::WorkspaceTransport` describe I/O. The shared native adapter uses the existing `EditClient`; the browser adapter uses the existing exact-origin web-session routes. Returned values feed the same UI state handlers. Shared screens may use domain wire records; they never own HTTP, database or account secrets.

## Custom GPUI controls

When Kit cannot reproduce a required interaction, extend GPUI in `crates/boardcraft-ui`; do not route around it. A change MUST NOT add HTML, CSS, JavaScript, React/TSX, a webview, an iframe or a DOM overlay to the wasm client, and MUST NOT keep a web-only control in `crates/web`. A native-only shortcut that leaves another client without the interaction is a missing shared control.

Put the reusable control in `crates/boardcraft-ui` as a library. Generic controls accept display values, state and events and remain independent of domain entities, database, routing, services and test data. Shared application screens may compose domain records through the transport boundaries above; they MUST NOT depend on a client binary. The calling client maps control events to Boardcraft operations. Every control ships with a runnable synthetic example, an interaction test, documented keyboard, focus and accessibility behaviour and a note on the missing Kit capability. It MUST compile for the native targets and `wasm32-unknown-unknown`; record which targets were exercised. Controls here are kept upstream-ready: generic, domain-free and documented, so they can be shared or proposed later. An upstream contribution is not required for a feature. The register is [Shared GPUI components](gpui-components.md).
