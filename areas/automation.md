---
id: automation
name: Automation engine
order: 7
percent: 100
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
- [x] Button-click, conversation, mention and reaction triggers
- [x] People and date actions on real board columns
- [x] Disable recipes when their column, status label or group becomes unavailable
- [x] Resolve imported assignment recipes as an owner and prevent duplicate execution
- [x] Recover unfinished recipes after restarting the client
- [x] Search individual recipe fields and select results by keyboard or touch
- [x] Android connected run observed on a device

## Notes

The engine now stores the full closed definition: 8 trigger kinds, 4 condition operators, 9 action kinds, AND/OR modes, conditional action groups, notification recipients and date bases. Migration 19 converts the first fixed rename rule into a `column_changed(Name)` rule with a creator notification, preserving its run history. The store owns catalog, paginated rules, revision conflicts, idempotent create, the 250-rule limit, enable/disable and archive/restore.

The executor runs inside the caller's mutation transaction. It matches saved triggers and conditions, executes status changes, group moves and notifications, enqueues the resulting column changes for downstream rules, stores trigger/action snapshots and uses a durable idempotency key so an accepted transition cannot apply twice. Host routes cover catalog, rules and history; the host hooks item creation, name, status, single-group moves and selection moves. Board tests cover the engine, replay safety, condition failure and migration; the loopback test covers owner/member routes, execution and the inbox.

Windows, browser and Android now mount the same retained `boardcraft_ui::automation::AutomationPanel`, opened by the shared board workspace. Manage, history, trigger/condition/action/conditional-group wizard, notification composer, drafts, loading/errors and result handling live once in `crates/boardcraft-ui/src/automation.rs`. Presentation conditions stack and enlarge controls on mobile. Shell adapters perform only native or browser I/O. The former three client implementations and their duplicated draft state were removed.

2026-11-29: browser Computer Use created and saved an item-created → Notify creator recipe through the shared wizard/composer. On a fresh common Review fixture, Windows disabled the seeded comparison rule (revision 2); Android read it, enabled it (revision 3), opened history/details/edit/composer and saved an update (revision 4). Chrome and Windows read accepted revisions. The final audit also fixed retained-rule editor slot allocation so adding/removing conditions/actions cannot alias existing controls. Automation 55→58% credits these observed screens. The Android connected engine-run checkbox remains open: viewing empty history and saving a rule does not prove event delivery on device.

2026-12-17 — The owner included imported-rule resolution, restart recovery and searchable field menus. Review has no unresolved import or Assigned column. The owner chose database and GPUI verification for this case. The owner chooses an available product status column and assignable person, records a decision and explicitly enables a resolved recipe. A matching existing assignment makes the import obsolete. No historical changes are replayed.

Recipe changes and review decisions use the existing per-user and per-board draft store. The panel supports conflict review, field filtering, dependency notices and both current and legacy history snapshots. MAUI exposes Automations directly in Board actions through the embedded board menu. Its separate Activity Log opens a native sheet. The shared Rust mobile presentation uses Board actions → Automations and then Manage or Run history. Windows and web use Automate or Activity log → Other activities → Automation activity. All three render the same board-owned panel in the shared workspace.

Button, update, reply, mention, reaction and people events use the same executor. Adding or changing a reaction carries the actor, post, link and reaction into notification expansion. Repeated reactions and removals generate no new reaction run. Removing a referenced column, status choice or group disables dependent recipes, including references inside conditional branches.

The owner excluded cosmetic differences in the order of the three CRM cards and chose to retain the shared Boardcraft theme. Tuesday imported the rules at positions 0–2. Boardcraft used the normal position for manually created recipes. Trigger and action order within each recipe still count toward parity.

The owner required the same board data for the comparison. The sorted names of all 1,608 CRM items, including repeated names, matched Tuesday's active CRM - OLD board. The 4,598 populated item-name/value pairs also matched for Created, Status (Active), Installed, payment status and payment date. Tuesday also retains a deleted CRM copy with disabled rules. The owner chose enabled rules in Boardcraft, matching the active board.

On Review, Android restored the unsaved update → assign item creator recipe after a forced restart. Android then created a temporary Working on it → Done recipe. Changing the verification item's status returned it to green and produced a Succeeded run with the expected trigger and action. The rule was disabled and archived. The focused database cases cover failed date cascades followed by a successful retry, duplicate transitions, posts, replies, assignments and button clicks. A host test covers the owner decision, stale revision and member denial.

The final Android checks used Board actions → Automations. The CRM payment status rule displayed its complete name below the single-line input, wrapped its sentence fields without overlap and showed a zero-day offset. Review → Run history → Open item loaded Done on the correct item. Web preserved an edited name after a concurrent Android save, reviewed revision 5, then restored the original name at disabled revision 6. All 17 focused GPUI checks, five database cases and one host test passed.

The Windows development executable closed on the Docker guest before reaching a usable window. The rebuilt optimized Windows release launched and recovered an unsaved update trigger and its name across a full restart. Windows and web both filtered the CRM column picker, dismissed it with Escape and displayed Today plus 0 days. All three clients showed the successful Review run. Automation engine reached 100% of the owner-agreed workflows on 2026-12-17.
