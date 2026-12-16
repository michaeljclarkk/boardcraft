---
id: teams
name: Teams and users
order: 3
percent: 85
code: crates/account/src/users.rs, crates/mobile-edit-host/src/teams.rs, crates/boardcraft-ui/src/workspace/directory.rs
---
# Teams and users

Users, roles, teams and membership: create and manage accounts, assign roles, add people to teams and keep access rules consistent with board permissions.

## Workflows

- [x] List and search users
- [x] Create, rename, disable, reactivate and delete a user
- [x] Assign a role and team
- [x] Add or remove a team member
- [x] See the effective access for a user
- [x] Recover from concurrent edits, soft deletion and restoration
- [x] Review and end another account's sessions
- [ ] Verify team targeting across assignments, mentions, automations and notifications

- [ ] Verify the Users and Sessions sidebar and mobile drawer on the latest three builds
- [ ] Recheck the Add users picker after another client creates an account and the People column before opening its editor

**Paused at 85% on 2026-12-16.** This estimate credits the verified directory and team lifecycle. The live delivery chain, final client builds, sidebar comparison and paging with more than 50 accounts remain open.

## Owner-defined scope, 2026-12-16

Include the Administration sidebar for Users and Sessions. Include Admin, Member, Viewer and Guest, the login reset request, reset status, password changes and email setup guidance. The Owner excluded actual email sending from the completion criteria. Include team assignment, mentions, automations and in-app notification delivery. A subscription does not grant board access.

## Reference audit

- Administration → Directory → Users lists 50 accounts per page. Search matches login names and email. A role filter narrows the result. The editor retains a failed draft and requires a fresh revision after a conflict. Password changes and deactivation revoke sessions. An administrator cannot change their own role, disable their account or delete it.
- Teams has an account-wide list, My teams, name search, paging, profile links, create and edit forms, avatars, a share link, Users and Content tabs, requests and recovery. Active teams are visible to administrators, members and viewers. Guests can open only invited Shareable boards and cannot browse the directory. The reference has no private-team switch. Members can leave. A team owner can claim sole ownership, and ordinary changes cannot remove the last owner. Only an administrator restores deleted teams.
- Team IDs survive renames and soft deletion. Assignment and mention choices exclude unavailable teams. Current members drive personal filters and notification expansion. Existing board and workspace permissions remain authoritative.
- Mobile opens Teams and Administration from account settings. Back dismisses a nested editor first. Desktop and web use the account menu.

## Notes

The account menu and App Settings open one Rust directory. Administrators can review sessions and revoke another account's sessions. The Users editor also exposes effective workspace, board and team access. The board picker, automation actions and mention delivery resolve team IDs against current membership. See [workflow observations](../docs/workflows.md#2026-12-16--teams-and-users) for the limits of the running checks.
