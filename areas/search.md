---
id: search
name: Search
order: 15
percent: 45
code: crates/boardcraft-ui/src/board_search.rs, crates/boardcraft-ui/src/global_search.rs, crates/boardcraft-ui/src/global_search, crates/boardcraft-ui/src/navigation.rs, crates/mobile-edit-host/src/global_search, crates/mobile-edit-client/src/global_search.rs
---
# Search

Board, workspace and global search. Results respect access and return the record, not just a label.

## Workflows

- [x] Filter the board list
- [ ] Search items in a board
- [x] Search across workspaces with Search Everything and Quick search
- [ ] Respect access and empty states
- [x] Open the exact active board or item and return to the retained search
- [ ] Open archived records and documents from search

## Notes

Search 10→45% credits the owner-accepted Windows and Android search and the browser checks for both entry points, exact results, retained filters, sorting, paging, empty results and a People preview. In-board comparison, live permission and recovery checks, and the remaining result destinations and actions are open. See the [workflow register](../docs/workflows.md) and [current gaps](../docs/gaps.md).
