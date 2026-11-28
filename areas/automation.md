---
id: automation
name: Automation engine
order: 7
percent: 58
code: crates/board/src/automation, crates/boardcraft-ui/src/automation.rs, crates/boardcraft-ui/src/automation
---
# Automation engine

Triggers, conditions, actions, scheduling and retries. Port the rule engine, its editor UI and its desktop/browser/Android behaviour together.

## Workflows

- [x] List, search and page automation rules, including archived rules
- [x] Create and edit a trigger, condition and action, including conditional groups
- [x] Enable, disable, archive, restore and duplicate a rule
- [x] Run an automation from item creation, rename, status and group changes
- [x] Retry or replay an accepted transition without double effects
- [x] Inspect the run result and its stored snapshots
- [x] Shared Manage/Run history/wizard panels connected to Windows, browser and Android
- [ ] Button-click, conversation, mention and reaction triggers
- [ ] People and date actions on real board columns
- [ ] Android connected run observed on a device

## Notes

The engine now stores the full closed definition: 8 trigger kinds, 4 condition operators, 9 action kinds, AND/OR modes, conditional action groups, notification recipients and date bases. Migration 19 converts the first fixed rename rule into a `column_changed(Name)` rule with a creator notification, preserving its run history. The store owns catalog, paginated rules, revision conflicts, idempotent create, the 250-rule limit, enable/disable and archive/restore.

The executor runs inside the caller's mutation transaction. It matches saved triggers and conditions, executes status changes, group moves and notifications, enqueues the resulting column changes for downstream rules, stores trigger/action snapshots and uses a durable idempotency key so an accepted transition cannot apply twice. Host routes cover catalog, rules and history; the host hooks item creation, name, status, single-group moves and selection moves. Board tests cover the engine, replay safety, condition failure and migration; the loopback test covers owner/member routes, execution and the inbox.

Windows, browser and Android now mount the same retained `boardcraft_ui::automation::AutomationPanel`, opened by the shared board workspace. Manage, history, trigger/condition/action/conditional-group wizard, notification composer, drafts, loading/errors and result handling live once in `crates/boardcraft-ui/src/automation.rs`. Presentation conditions stack and enlarge controls on mobile. Shell adapters perform only native or browser I/O. The former three client implementations and their duplicated draft state were removed.

2026-11-29: browser Computer Use created and saved an item-created → Notify creator recipe through the shared wizard/composer. On a fresh common Review fixture, Windows disabled the seeded comparison rule (revision 2); Android read it, enabled it (revision 3), opened history/details/edit/composer and saved an update (revision 4). Chrome and Windows read accepted revisions. The final audit also fixed retained-rule editor slot allocation so adding/removing conditions/actions cannot alias existing controls. Automation 55→58% credits these observed screens. The Android connected engine-run checkbox remains open: viewing empty history and saving a rule does not prove event delivery on device.

Not ported: button columns and their click trigger, conversation/mention/reaction events (the Conversations area is not ported), people/date actions (those column types are not ported), and dependency tracking when a referenced column or group is removed. Full reference visual parity, all trigger/action combinations and live failure/retry/history-detail journeys remain open.
