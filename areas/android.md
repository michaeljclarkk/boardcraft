---
id: android
name: Android
order: 16
percent: 30
code: crates/boardcraft-ui/src, android/src
---
# Android

the reference mobile app's phone screens: native Home (Rise and shine), Chats (Pal), My Work, Notifications and the item screen; the board keeps the reference app's board content with a native top bar and dock; More is deprecated into App Settings. Each screen is built once in the shared UI and presented only on mobile. Boardcraft's Android target is only the dedicated Pixel 10 AVD `Reference_Test_Pixel_16G` at `emulator-5556`; the old `Rustday_Edit_X64` emulator and every other device are not boardcraft targets.

## Workflows

- [x] Sign in and restore a session on cold launch
- [x] Open a visible board from the picker
- [~] Home: greeting, Catch Up, favorites, recently visited, workspaces
- [ ] Chats (Pal)
- [ ] My Work: filters, buckets, item rows, create item
- [ ] Notifications: filters, search, read/delete, settings
- [ ] App Settings replacing More
- [x] Board native top controls: back, title, search, more, view picker, add view
- [ ] Item screen: native header, Columns/Updates/Files/Item Card tabs, write-update dock
- [~] Floating tab bar on native phone pages (Home + Notifications only so far)
- [ ] Dock follows the current screen: board quick find/filters/home, item write update
- [ ] Main table, groups and item editing
- [ ] Archive, trash and recovery
- [ ] Touch, keyboard dismissal and system Back

## Notes

2026-12-02 mobile board chrome: the phone board now matches the reference app's chrome — the verified back/title/overflow bar, then the full-width view row (table glyph, current view name, chevron) with the separate square "+" add view, and no desktop `Main table` tab strip or `New item/Filter/Views/Automate` toolbar. The row opens the existing saved-view picker; selecting a view renames the row and applies its filters. `+` performs the smallest real create-view operation (a Table view through the existing `save_view`), then opens it. The dock now reads `Quick find` as its label/placeholder and filters the shared board table on the existing 250ms search. Verified on `emulator-5556` against the reference app's board on `emulator-5554`: opening the picker (the existing dialog listed `Artwork`, then the new `Table`), selecting `Artwork` (row name + 1 matching item + dock query), pressing `+` (created and opened `Table`, dock cleared), quick-find typing `Sketch` (1 matching item, clear × and Cancel), and the dock Filter opening Quick filters after the toolbar removal. Windows was rebuilt and still shows the title/Share row, Main table tab, toolbar, tools row and board address. Subagents (both `deepseek/deepseek-flash`): UI `ses_dcbfc96adffeY11auj1VUFiTqT`, cross-platform `ses_dcbfc96abffe6stuEe0Lrs7mN2`; the cross-platform audit changed no shell. Checks: UI 276, `workspace::tests` 18, rustfmt on touched files, desktop build, Android x86_64 build and signed APK. Open on this screen: the dock's magnifier/Filter/Home render as text because inline SVG assets are blank on the pinned Android host, the row chevron is the shared `v` glyph, the mobile saved-view picker is the existing dialog rather than the reference app's searchable bottom sheet, `+` creates a Table view directly instead of the reference's kind chooser, and the Home quick-search screen the owner requested is still unbuilt.

2026-12-02 mobile Home slice: `Workspace` now lands on the shared Home screen for the Mobile presentation: local-time greeting and initials, Catch Up unread count, My favorites (cards or the reference empty copy), Recently visited, Workspaces, loading/retry that keeps the loaded list, and working favorite stars. The floating bar is wired for Home and Notifications only; Chats, My Work and More are not rendered until their screens exist, and the bar grows to the reference's five slots as those slices land. Server additions: `board_favorites`, `board_visits`, `GET /navigation/home`, favorites/visit mutations, and `account_theme_preferences` keyed by account and surface (`app`/`web`) with the reference app's Light/Dark/Night palettes; Home and the bar read the resolved palette from the server, not local color constants. Android 15 edge-to-edge means the shell reports `status_bar_height` to `Workspace::set_safe_area`, so Home and the board bar start below the status bar. Verified on `emulator-5556` against the reference app Home on `emulator-5554`: both states of My favorites, the recently visited row, opening Review and Back, unfavoriting and cold-launch persistence; setting the app preference to light over GraphQL changed the cold-launched Home palette, then it was restored to dark. Windows was rebuilt, signed in and still shows the desktop Review layout with no Home or tab bar. Checks: UI 274, `workspace::tests` 18, client Home, `cargo check` UI/host, desktop build, Android x86_64 build and signed APK. Still open: the two-slot bar, the desktop-shaped Notifications content, Home's profile/search/section-arrow destinations, workspace-row navigation, pull-to-refresh, item recents, Catch Up creator avatars, the light-mode status-bar icons, and the browser bundle was not rebuilt/re-observed after this change.

2026-12-02: owner direction is mobile as its own app, not the desktop layout on a phone. Verified against `../Reference/Mobile/Reference.Mobile`: the tab bar has five tabs (`Shell/ShellTab.cs`), Home is native (`Views/HomeView.xaml`), Chats hosts Pal, My Work and Notifications are native (`Views/MyWorkView.xaml`, `Views/NotificationsView.xaml`), More is native (`Views/MoreView.xaml`) and is being deprecated into App Settings, the item is native (`Views/ItemView.xaml`), and the board is the only hosted web surface with a native top bar (`Views/ShellTopBar.xaml`) and dock (`Views/BoardDock.xaml`). `Shell/ShellNavigation.cs` chooses two dock modes — `boardFind` and `writeUpdate`; `Views/ShellTabBar.xaml` is shown only on native pages. Home's data is the web's `searchHome`/`catchUp` GraphQL plus `setBoardFavorite`. All of these are built once in the shared UI and presented only on mobile; Windows and browser keep the reference app's desktop layout from the same components and never present the mobile tab bar or dock. Next: the dock.

2026-12-02 board pass: the shared Workspace now renders a Mobile back/title/overflow bar (Share, Reload board) and omits the desktop `Boards/Notifications/People/Log out` and board-address rows. Verified on Pixel `emulator-5556` with the signed APK; Windows Review is unchanged. Still open on the board: the view picker + add view row, the desktop board toolbar (`New item/Filter/Views/Automate`), the `Quick find` dock label and search action. Home and the five-tab dock follow.

2026-11-29: connected Checkbox touch/rejection/Retry and seven captured activity entries were observed on the shared viewer 63449 while Windows and Chrome used the same board. Retry saved the retained Boolean at revision 9 without opening a keyboard. The final APK shows a visible tick: Android's OS asset adapter explicitly embeds the existing Check/Minus icons, avoiding debug-build paths on the Windows development machine. No renderer/state was added. Android 25→26%; the reference app's native server-load failure still prevents native-reference touch/rotation comparison, and the owner chose to keep the decimal-keyboard gap recorded.

2026-11-29 follow-up: owner-requested login-free debug APK `0.1-dev2` uses Review in memory and opens its shared board directly, without SignIn/Keystore. Same-key install/hash and cold activity launch passed; ARM64 runtime selected Vulkan instead of forced GL. The owner's missing-text screenshot is a separate rendering gap: final phone text/table visibility still needs screen observation. Percentage unchanged.

2026-11-29: owner-requested ARM64 debug APK installed/hash-verified on the pinned physical S23, with a verified private tailnet download and authenticated demo API. Ordinary launcher uses a build-configured server; session/draft storage is full-origin isolated and loopback compatible. Phone network reachability was checked, but no phone UI was opened or observed. No additional parity credit; see the progress log for artifact and checks.

Android presents the reference mobile app's phone screens from the shared UI: native Home, Chats, My Work, Notifications and item, the board with native top controls, the floating tab bar and the screen-driven dock. Windows and browser use the same shared components for the reference app's desktop layout and never present those mobile screens, the tab bar or the dock. Only lifecycle, Keystore, transport and the native feed remain in android/src; the separate Android renderer was deleted.

2026-11-29: preserved-data companion installation and connected Computer Use verified shared two-step sign-in, board picker, Review groups/table/dock, automation list, toggle, recipe details, empty history, edit wizard, notification composer/Done and Update automation. Windows and Chrome were running on the same fixture and read accepted rule revisions. Android 15→25% credits this connected journey. This is not full Android parity: archive/recovery/auxiliary-page paths, frozen-column gestures, IME dismissal, system Back and source-exact dimensions still require observation. Existing opt1 debug-build workaround remains.
