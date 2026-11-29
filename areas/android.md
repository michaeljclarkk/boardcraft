---
id: android
name: Android
order: 16
percent: 26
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

2026-11-29: connected Checkbox touch/rejection/Retry and seven captured activity entries were observed on the shared viewer 63449 while Windows and Chrome used the same board. Retry saved the retained Boolean at revision 9 without opening a keyboard. The final APK shows a visible tick: Android's OS asset adapter explicitly embeds the existing Check/Minus icons, avoiding debug-build paths on the Windows development machine. No renderer/state was added. Android 25→26%; the reference app's native server-load failure still prevents native-reference touch/rotation comparison, and the owner chose to keep the decimal-keyboard gap recorded.

2026-11-29 follow-up: owner-requested login-free debug APK `0.1-dev2` uses Review in memory and opens its shared board directly, without SignIn/Keystore. Same-key install/hash and cold activity launch passed; ARM64 runtime selected Vulkan instead of forced GL. The owner's missing-text screenshot is a separate rendering gap: final phone text/table visibility still needs screen observation. Percentage unchanged.

2026-11-29: owner-requested ARM64 debug APK installed/hash-verified on the pinned physical S23, with a verified private tailnet download and authenticated demo API. Ordinary launcher uses a build-configured server; session/draft storage is full-origin isolated and loopback compatible. Phone network reachability was checked, but no phone UI was opened or observed. No additional parity credit; see the progress log for artifact and checks.

Android mounts the same shared Workspace, Table, editors, filters, automation, notifications, activity and people screens as Windows/browser. Only lifecycle, Keystore, transport and the native feed remain in android/src. Mobile presentation conditions live in boardcraft-ui; the separate Android renderer was deleted.

2026-11-29: preserved-data companion installation and connected Computer Use verified shared two-step sign-in, board picker, Review groups/table/dock, automation list, toggle, recipe details, empty history, edit wizard, notification composer/Done and Update automation. Windows and Chrome were running on the same fixture and read accepted rule revisions. Android 15→25% credits this connected journey. This is not full Android parity: archive/recovery/auxiliary-page paths, frozen-column gestures, IME dismissal, system Back and source-exact dimensions still require observation. Existing opt1 debug-build workaround remains.
