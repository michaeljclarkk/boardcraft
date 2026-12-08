---
id: files
name: Files and conversations
order: 13
percent: 40
code: crates/boardcraft-ui/src/groups/files.rs, crates/boardcraft-ui/src/groups/files, crates/boardcraft-ui/src/media.rs, crates/board/src/store/files.rs, crates/mobile-edit-host/src/files.rs, crates/mobile-edit-client/src/files.rs
---
# Files and conversations

Attachments, previews, comments and chat. Files are stored once, previewed safely and reachable from the record they belong to.

## Workflows

- [x] Upload and attach a file to an item
- [x] Preview image, text, CSV and PDF
- [ ] Comment and reply on an item
- [ ] Open a workspace chat
- [x] Delete an attachment with its record

## Notes

2026-12-08: corrected from 0% on owner direction. The area was recorded as not started because its listed code home (`crates/files`, `crates/boardcraft-ui/src/files`) never existed; the attachment and preview work landed inside `crates/boardcraft-ui/src/groups/files.rs` and the `crates/**/files.rs` transport/store seams, and the preview is now reused by the board Files manager, the item Files tab and the standalone 1050 px dialog rather than being one column control.

Verified on Windows, Chrome and the dedicated Pixel: files-column upload and per-file lifecycle, the shared manager with count/paging/removal, Download through each shell's save adapter, MediaStore/Downloads on Android API 29+, the file purge job, and one preview implementation covering images (PNG/JPEG/GIF/WebP/BMP/AVIF), text/CSV, PDF (continuous scroll, thumbnails, search, selection, links), audio, H.264 video, DOCX/XLSX/ZIP listings and the unavailable-type note.

Not ported: comments and replies on an item, workspace chat. Those are two of the five workflows, so the area cannot be complete. The previews also carry recorded gaps (print, internal PDF destinations, codecs beyond H.264 8-bit 4:2:0, exact phone density/font/focus states) and 2026-12-08's PDF link change was verified by tests only, not in a running client.
