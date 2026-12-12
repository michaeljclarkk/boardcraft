---
id: files
name: Files and conversations
order: 13
percent: 70
code: crates/boardcraft-ui/src/groups/files.rs, crates/boardcraft-ui/src/groups/files, crates/boardcraft-ui/src/groups.rs, crates/boardcraft-ui/src/groups/map.rs, crates/boardcraft-ui/src/groups/map/kanban.rs, crates/boardcraft-ui/src/media.rs, crates/boardcraft-ui/src/item.rs, crates/boardcraft-ui/src/item/updates.rs, crates/boardcraft-ui/src/item/updates, crates/boardcraft-ui/assets/fonts, crates/boardcraft-ui/src/workspace.rs, crates/boardcraft-ui/src/workspace/tests.rs, crates/boardcraft-ui/src/session.rs, crates/boardcraft-ui/src/session/native.rs, crates/board/src/store/files.rs, crates/board/src/store/conversations.rs, crates/board/migrations, crates/mobile-edit-host/src/files.rs, crates/mobile-edit-host/src/conversations.rs, crates/mobile-edit-host/src/graphql.rs, crates/mobile-edit-client/src/files.rs, crates/mobile-edit-client/src/conversations.rs, crates/mobile-edit-client/src/gql.rs, crates/web/src/board_transport.rs, crates/web/src/binding.rs, crates/web/src/startup.rs, crates/desktop/src/main.rs, android/src/lib.rs
---
# Files and conversations

Attachments, previews, comments and chat. Files are stored once, previewed safely and reachable from the record they belong to.

## Workflows

- [x] Upload and attach a file to an item
- [x] Preview image, text, CSV and PDF
- [~] Comment and reply on an item: core updates, inline formatting, account mentions and atomic attachments connected; full rich authoring remains
- [ ] Open a workspace chat
- [x] Delete an attachment with its record

## Notes

2026-12-13: **70% retained.** One shared retained document editor now preserves and edits table/list structure, exposes the reference rich toolbar and opens the rich item pane from phone Aa with separate durable native/rich drafts. Accepted saves select Updates even when the dock opened from Files, following The Owner's Pixel5556 report; cancellation preserves the origin. Structural keyboard actions and recovery have focused shared checks. This is still the composer screen: mixed-size inline paint, cross-block selection/structural undo, full rich/media interaction and exact header/footer/reply layout remain before paging, reactions/Seen by, scheduling/email, row badges, previews and chat. [Current observations and limits](../docs/workflows.md#2026-12-13--structured-item-update-editing).

2026-12-12: **70% retained**, shared item update composer follow-up. The same `item/updates.rs` and screen-local `item/updates/composer.rs` own native text, inline formatting, atomic account mention tokens, retained attachment metadata and save recovery across all clients. Migration81 preserves accepted authoring format and associates atomic uploads with the existing update/file records. The item row now has a direct Updates bubble instead of an ellipsis; existing item commands remain on the row context menu. The phone's real write-update dock opens the same composer from every item tab and returns to the originating tab. Actual source desktop and native-phone observation exposed additional rich editing and mobile Aa-transition gaps, so neither this screen nor the area is complete. [Composer evidence and remaining work](../docs/workflows.md#2026-12-12--shared-item-update-composer).

2026-12-12: **40 →70%**, the owner-requested core item Updates milestone. One retained `item/updates.rs` implementation serves the Windows/browser item pane and the phone's Updates feed, reply thread and composer. Posting, replies, editing, pin/unpin, Like, deletion, account-scoped drafts, explicit stale-edit review, 100-root pages and accepted-change refresh use the same Rust rules and authorized GraphQL operations. Migration80 extends the existing scheduled publisher's `item_updates` table. It does not create a second post model.

Windows and Chrome read the same saved update/replies/reaction; Windows item-close and cold restart restore an unsent draft. A native post appears in the already-open browser pane without losing its draft; a phone reply appears in Chrome without reload. Dedicated5556 verifies text entry, retained reply drafts and sequential system Back through composer/thread/feed. Shared control checks19, including7 Updates checks, routing1, native disk journal1, PostgreSQL1 and protected native/browser HTTP1 pass. Source/Rust Chrome use the same1904×1023 dark window and Demo Tasks / Draft project brief. Source phone5554 could not be observed reliably through Computer Use; phone density and full source-mobile visual parity remain open. [Evidence and remaining work](../docs/workflows.md#2026-12-12--core-item-updates-and-replies).

**Next screen: finish the item update composer.** Complete the reference structured rich controls and native Aa transition, team/AI mention behavior and automation consequences, and attachment media placement/progress/cancellation. Then finish bounded reply/thread reads and off-page recovery, full reactions/Seen by, scheduled/email authoring, row count badges and workspace chat. Existing preview gaps below remain. The source has a visual rich editor; no separate source-mode product control was observed.

2026-12-08: corrected from 0% on owner direction. The area was recorded as not started because its listed code home (`crates/files`, `crates/boardcraft-ui/src/files`) never existed; the attachment and preview work landed inside `crates/boardcraft-ui/src/groups/files.rs` and the `crates/**/files.rs` transport/store seams, and the preview is now reused by the board Files manager, the item Files tab and the standalone 1050 px dialog rather than being one column control.

Verified on Windows, Chrome and the dedicated Pixel: files-column upload and per-file lifecycle, the shared manager with count/paging/removal, Download through each shell's save adapter, MediaStore/Downloads on Android API 29+, the file purge job, and one preview implementation covering images (PNG/JPEG/GIF/WebP/BMP/AVIF), text/CSV, PDF (continuous scroll, thumbnails, search, selection, links), audio, H.264 video, DOCX/XLSX/ZIP listings and the unavailable-type note.

At that checkpoint, comments/replies and workspace chat were unported. Core item updates are now covered by the newer milestone above; advanced updates and workspace chat remain open. Previews also carry recorded gaps (print, internal PDF destinations, codecs beyond H.264 8-bit 4:2:0, exact phone density/font/focus states) and 2026-12-08's PDF link change was verified by tests only, not in a running client.
