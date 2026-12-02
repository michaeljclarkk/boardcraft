---
id: search
name: Search
order: 15
percent: 10
code: crates/board/src/search, crates/boardcraft-ui/src/board_search.rs, crates/boardcraft-ui/src/navigation.rs
---
# Search

Board, workspace and global search. Results respect access and return the record, not just a label.

## Workflows

- [x] Filter the board list
- [ ] Search items in a board
- [ ] Search across workspaces
- [ ] Respect access and empty states
- [ ] Open the exact result

## Notes

The board-list filter and the phone's Home Quick Search exist. Quick Search resolves active boards, items and workspaces through navigation access rules and remembers the reader's queries when opening results. The full Search Everything filters and previews and the outstanding mobile destination comparisons remain open. See the [workflow register](../docs/workflows.md).
