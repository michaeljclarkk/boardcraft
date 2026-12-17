---
id: search
name: Search
order: 15
percent: 100
code: crates/boardcraft-ui/src/board_search.rs, crates/boardcraft-ui/src/global_search.rs, crates/boardcraft-ui/src/global_search, crates/boardcraft-ui/src/navigation.rs, crates/mobile-edit-host/src/global_search, crates/mobile-edit-client/src/global_search.rs
---
# Search

Board, workspace and global search. Results respect access and return the record, not just a label.

## Workflows

- [x] Filter the board list
- [x] Search items in a board
- [x] Search across workspaces with Search Everything and Quick search
- [x] Respect access and empty states
- [x] Open the exact active board or item and return to the retained search
- [x] Open archived records and documents from search

## Notes

## 2026-12-17 checkpoint

60% credits the previous browser and mobile checks, the Windows CRM comparison and focused permission, export, destination and paging tests. The owner paused before verification of the rebuilt clients. See [workflow evidence](../docs/workflows.md#2026-12-17--search-checkpoint).

Match Tuesday’s unavailable messages for Agents and standalone Dashboards. Groups are filters and item context. The owner included the complete nested GraphQL board fragments, including mirror and time-tracking fields. Leave CRM unchanged. Use private Review for update accuracy because the CRM databases differ.

## 2026-12-17 completion

All six Search workflows reached 100% across Windows, integrated-browser WASM and the approved Pixel. [Workflow evidence](../docs/workflows.md#2026-12-17--search-on-the-second-workstation) covers live access changes, previews, retry, realtime refresh, large-board timings, nested GraphQL fragments and matching workbook downloads. Document searches show clean snippets and open the matching document. The separate document editor still displays stored paragraph tags in Content.
