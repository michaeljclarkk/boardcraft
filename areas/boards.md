---
id: boards
name: Boards, groups and items
order: 4
percent: 76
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
- [x] Bulk actions and undo across clients
- [x] Duplicate, Export, Convert and cross-board Move on the shared Main table

## Notes

On 2026-12-09 row-menu Move and drag reorder both saved while leaving the Main table controls disabled. The shared Rust table now uses its windowed read after Move and accepts a live refresh that already reflects the saved reorder. Windows, the dedicated Pixel and maximized Chrome each performed both actions and accepted a subsequent row selection without a reload. The same-board parent Move still leaves the child's group at the source. [Workflow checks](../docs/workflows.md#2026-12-09--main-table-remains-usable-after-move-and-reorder)

On 2026-12-09 Windows, the dedicated Pixel and maximized Chrome completed Duplicate, CSV Export, both Convert directions and cross-board Move on imported board `7ca3ea3a…`. The transfer preserved the parent and subitem, mapped Category to an existing destination column, and preserved Recorded dates in both new and existing columns. The reference observations and remaining input gaps are in the [workflow register](../docs/workflows.md#2026-12-09--main-table-duplicate-export-convert-and-cross-board-move).

The desktop and wasm paths share the main table, group operations, column clipping and the header resize. On 2026-12-09 the imported 6,634-item **Software Development (Live Tuesday)** board replaced the small Review fixture for comparison: status cells fill their saved width, truncated header titles no longer paint over neighbours, and an 8 px header divider resizes and persists `Category 110`, `Recorded 124/164` through SQL and reloads on Windows and Chrome. The shared table also stops a group-heading drag from swallowing clicks inside an open dialog, so the Column menu's Rename column now opens settings from every row of the menu.

On 2026-12-09 the Main table gained the reference's grouped descendant presentation. Root rows carry the expand chevron; an expanded parent inserts an indented Subitem block with its own column header, the children in physical order and `+ Add subitem`. The group heading reads `N items / M subitems`, the frozen name lane, horizontal pan and group summaries keep their geometry, and the item details panel has no subitem tab because the reference's same item (`Files preview fixture`) exposes only Updates, Files, Activity Log and Scheduled. `parentItemId` is carried end-to-end through the store, GraphQL selection and `SavedItem`, and creating a child reuses the authorized create path with `parentItemId`; child selection, move, rename and archive use the existing item paths. On Windows the first Software Errors parent expanded and `Subitem probe desktop` was created (heading `27 items / 67 -> 68 subitems`); on the dedicated Pixel, `Anmol's Coffee at Drift Cafe` expanded and `Mobile…` was created through the shared add row; a later Windows read showed `Approved Bug Fix Development 21 items / 1 subitems`, proving the Pixel write. Chrome rendered the same counts and chevrons after a rebuilt bundle, but its canvas still refused trusted synthetic clicks. Subitems are intentionally omitted while a text/filter search is active because the structure projection matches roots only; the remaining bulk action/undo parity is open.

On 2026-12-09 batch selection gained the reference's lifecycle copy and undo. The Archive/Delete dialogs now read `N selected item(s). Any subitems move with their parent.`, the first six names in wrapping chips, `These items and their subitems will be hidden. Restore them from Archived & deleted content on this board.`, and `Confirm`. A successful batch shows `N items were archived|deleted` with `Undo`/`Dismiss`; Undo restores each selected root through the existing lifecycle endpoint with the advanced item revision and sequential board revisions, not a new history system. Windows and the dedicated Pixel `Tuesday_Test_Pixel_16G` archived and deleted the 7-item group, restored all 7 through Undo, and the Pixel also moved one row into another group and back through `Move to`. The phone selection bar is now compact enough to show `Change label…`, Archive, Delete, Move to and clear above the dock. Open: Duplicate, Export and Convert are not ported; cross-board move and column mapping stay same-board-only; the desktop row-checkbox and dialog Select did not respond to this run's pointer input (the shared checks and Pixel taps pass); the phone truncates `Change label…` and offsets the `Move to` hit box; Chrome trusted clicks remain unavailable. [Bulk checks](../docs/workflows.md#2026-12-09--bulk-actions-and-undo-on-the-main-table)
