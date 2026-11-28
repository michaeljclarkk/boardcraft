---
id: accounts
name: Accounts and access
order: 2
percent: 35
code: crates/account/src, crates/mobile-edit-host/src/access.rs, crates/boardcraft-ui/src/login.rs, crates/desktop/src/connected.rs, crates/web/src/shell.rs, android/src/login.rs
---
# Accounts and access

Sign-in, sessions, roles, workspace and board visibility, and permissions. A board action is allowed only when the owning rule says so.

## Workflows

- [x] Sign in with identifier and password
- [x] Resolve and revoke a session
- [x] List visible boards for the signed-in account
- [ ] Account management, roles and teams
- [ ] Workspace permissions and sharing

## Notes

Viewer and Member paths exist. Account administration and teams are not ported.
