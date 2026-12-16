---
id: accounts
name: Accounts and access
order: 2
percent: 100
code: crates/account/src, crates/board/src/store, crates/board/src/views/forms.rs, crates/board/migrations, crates/mobile-edit-client/src, crates/mobile-edit-host/src, crates/mobile-edit-host/migrations, crates/boardcraft-ui/src, crates/desktop/src/connected.rs, crates/web/src/shell.rs, android/src
---
# Accounts and access

Sign-in, sessions, roles, workspace and board visibility, and permissions. A board action is allowed only when the owning rule says so.

## Workflows

- [x] Sign in with identifier and password
- [x] Resolve and revoke a session
- [x] List visible boards for the signed-in account
- [x] Account management, roles and teams (see [Teams and users](teams.md))
- [x] Compare role permissions as Admin
- [x] Preview eligible boards, add co-owners and skip stale selections in Administration
- [x] Read and update account display name and defaults via GraphQL with revision checks
- [x] Verify persistent sign-in, explicit logout, administrator revocation and password recovery
- [x] Generate, reveal, copy, regenerate and revoke a personal key
- [x] Use the current role across GraphQL, MCP and the Monday compatibility endpoints
- [x] Workspace permissions and sharing
- [x] Create, rename, soft-delete and restore workspaces
- [x] Enforce the legacy Approved checkbox separately from ordinary columns
- [x] Edit personal information, schedule time off, set working status and regional preferences
- [x] Save notification channels and check local outbound mail and inbound replies
- [x] Configure My Pal, provider credentials and five per-user permissions
- [x] Verify authenticated Tuesday MCP requests, GraphQL access and Monday-compatible operations
- [x] Preview ordinary and grouped CSV, validate existing-board rows and replay captured Monday changes

## Notes

Verified the agreed scope on 2026-12-17. The persistent Windows, Chrome and dedicated Android clients share the Rust settings screens. Chrome permission handling and connected native alerts count here. Background push belongs to Notifications. See the [workflow observations](../docs/workflows.md#2026-12-17--accounts-and-access) for the local mail round trip, authenticated API checks and saved capture replay.

### Owner clarification, 2026-12-17

This supersedes the pause below. Include My Pal settings, the five saved tool permissions, provider administration and access checks. Verify key handling locally. AI execution, chat tools, undo and thread responses belong to Pal. Sidekick OAuth, Aircall, LiteDB and Admin history remain excluded. Keep the owner-only Default status labels shortcut. Account name and administration defaults remain GraphQL-only.

Cover ordinary and grouped CSV previews and existing-board validation. Workbook decoding and new-board file imports stay in Import and export. Use the saved Monday capture and local records only. Test mail through a local relay. Use Tuesday's unchanged requests with authenticated accounts and all 13 included MCP tools. Do not enable unsigned impersonation. For missing operations in other product areas, verify the underlying access rules here and track the resolvers in their own areas.

The Teams and users work already delivered account lifecycle, roles, team membership, effective access, reset requests and session management. Reuse the same directory and current account checks.

The new-board wizard's `validateCsvImport` stays in Import and export. Test inbound replies locally, including duplicate messages and access changes. Retain the earlier visual checks for unchanged workflows and recheck changed screens on all three clients.

## Owner-defined scope, 2026-12-16

Include Windows Credential Manager, browser session restoration after a server restart, Android Keystore, workspace membership, board visibility, enforcement and recovery. A personal key is shared across GraphQL, MCP and the Monday compatibility layer. Include workspace creation and deletion with recovery, and the legacy Approved field on the original board and the local boardcraft test board. The Owner deferred Admin history and excluded LiteDB, Aircall and Sidekick OAuth. Unchanged Tuesday MCP clients and the remaining GraphQL product operations are required for completion. Board ownership includes the interactive screen. Account display name and defaults are GraphQL-only. Test notification email locally without sending. Monday transfers are limited to the approved source board, referenced people and attachments. Match stored identities, unique email and unique exact names before adding inactive accounts. Preserve the signed-in Tuesday account and use the reference source for signed-out screens.

### Owner pause on 2026-12-16

85% verified. Personal settings screens and the Chrome notification permission prompt are included. My Sidekick, Sidekick OAuth, Aircall, LiteDB and Admin history are excluded. Account name and defaults are GraphQL only. Test email locally without delivery. Use local records and the saved capture for sync and related boards. Workbook decoding and new-board files stay in Import and export. Open work includes the final three-client personal settings comparison, remaining GraphQL product operations and end-to-end compatibility with unchanged Tuesday MCP clients.
