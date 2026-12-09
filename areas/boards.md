---
id: boards
name: Boards, groups and items
order: 4
percent: 60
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
- [ ] Subitems and item hierarchy
- [ ] Bulk actions and undo across clients

## Notes

The desktop and wasm paths share the main table, group operations, column clipping and the header resize. On 2026-12-09 the imported 6,634-item **Software Development (Live the reference app)** board replaced the small Review fixture for comparison: status cells fill their saved width, truncated header titles no longer paint over neighbours, and an 8 px header divider resizes and persists `Category 110`, `Recorded 124/164` through SQL and reloads on Windows and Chrome. The shared table also stops a group-heading drag from swallowing clicks inside an open dialog, so the Column menu's Rename column now opens settings from every row of the menu.

Subitems are still stored (`board_items.parent_item_id`) but render flat, and the reference's grouped descendant presentation plus the remaining bulk action/undo parity are open.
