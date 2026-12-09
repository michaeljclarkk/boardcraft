---
id: boards
name: Boards, groups and items
order: 4
percent: 64
code: crates/board/src, crates/boardcraft-ui/src/workspace.rs, crates/boardcraft-ui/src/navigation.rs, crates/boardcraft-ui/src/groups.rs, crates/boardcraft-ui/src/groups, crates/boardcraft-ui/src/board_view.rs
---
# Boards, groups and items

The board list, groups, items, rename, ordering, selection, move, archive and trash, across desktop, browser and Android.

## Workflows

- [x] List and open boards
- [x] Rename an item and keep it after reopen
- [x] Create, edit, fold and reorder groups
- [x] Select, move, archive and trash items
- [x] Resize columns by dragging the header divider, on the same board and save path as Column settings
- [x] Subitems and item hierarchy
- [ ] Bulk actions and undo across clients

## Notes

The desktop and wasm paths share the main table, group operations, column clipping and the header resize. On 2026-12-09 the imported 6,634-item **Software Development (Live Tuesday)** board replaced the small Review fixture for comparison: status cells fill their saved width, truncated header titles no longer paint over neighbours, and an 8 px header divider resizes and persists `Category 110`, `Recorded 124/164` through SQL and reloads on Windows and Chrome. The shared table also stops a group-heading drag from swallowing clicks inside an open dialog, so the Column menu's Rename column now opens settings from every row of the menu.

On 2026-12-09 the Main table gained the reference's grouped descendant presentation. Root rows carry the expand chevron; an expanded parent inserts an indented Subitem block with its own column header, the children in physical order and `+ Add subitem`. The group heading reads `N items / M subitems`, the frozen name lane, horizontal pan and group summaries keep their geometry, and the item details panel has no subitem tab because the reference's same item (`Files preview fixture`) exposes only Updates, Files, Activity Log and Scheduled. `parentItemId` is carried end-to-end through the store, GraphQL selection and `SavedItem`, and creating a child reuses the authorized create path with `parentItemId`; child selection, move, rename and archive use the existing item paths. On Windows the first Software Errors parent expanded and `Subitem probe desktop` was created (heading `27 items / 67 -> 68 subitems`); on the dedicated Pixel, `Anmol's Coffee at Drift Cafe` expanded and `Mobile…` was created through the shared add row; a later Windows read showed `Approved Bug Fix Development 21 items / 1 subitems`, proving the Pixel write. Chrome rendered the same counts and chevrons after a rebuilt bundle, but its canvas still refused trusted synthetic clicks. Subitems are intentionally omitted while a text/filter search is active because the structure projection matches roots only; the remaining bulk action/undo parity is open.
