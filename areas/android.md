---
id: android
name: Android
order: 16
percent: 25
code: crates/boardcraft-ui/src, android/src
---
# Android

Native Android parity with the desktop journey: sign-in, sessions, board list, groups, items and recovery on a phone.

## Workflows

- [x] Sign in and restore a session on cold launch
- [x] Open a visible board from the picker
- [ ] Main table, groups and item editing
- [ ] Archive, trash and recovery
- [ ] Touch, keyboard dismissal and system Back

## Notes

Android mounts the same shared Workspace, Table, editors, filters, automation, notifications, activity and people screens as Windows/browser. Only lifecycle, Keystore, transport and the native feed remain in android/src. Mobile presentation conditions live in boardcraft-ui; the separate Android renderer was deleted.

2026-11-29: preserved-data companion installation and connected Computer Use verified shared two-step sign-in, board picker, Review groups/table/dock, automation list, toggle, recipe details, empty history, edit wizard, notification composer/Done and Update automation. Windows and Chrome were running on the same fixture and read accepted rule revisions. Android 15→25% credits this connected journey. This is not full Android parity: archive/recovery/auxiliary-page paths, frozen-column gestures, IME dismissal, system Back and source-exact dimensions still require observation. Existing opt1 debug-build workaround remains.
