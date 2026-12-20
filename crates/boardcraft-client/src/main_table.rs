use crate::*;

#[cfg(all(test, not(target_family = "wasm")))]
fn revision(headers: &ureq::http::HeaderMap, key: &str) -> Result<i64, EditError> {
    let mut values = headers.get_all(key).iter();
    let value = values
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .ok_or(EditError::Transport)?;
    if values.next().is_some() {
        return Err(EditError::Transport);
    }
    Ok(value)
}

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    pub fn read_table_structure(
        &self,
        board: Uuid,
        query: &TableViewQuery,
    ) -> Result<MainTableRead, EditError> {
        let (structure, meta): (TableStructure, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/main-table/structure"),
            Some(serde_json::to_value(query).map_err(|_| EditError::InvalidDraft)?),
        )?;
        structure.checked(board, query, meta)
    }
    pub fn read_table_window(
        &self,
        board: Uuid,
        query: &TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> Result<TableWindow, EditError> {
        let (window, _): (TableWindow, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/main-table/window/{offset}/{limit}"),
            Some(serde_json::to_value(query).map_err(|_| EditError::InvalidDraft)?),
        )?;
        window.checked_view(offset, limit)
    }
    pub fn read_projected_table_view_item(
        &self,
        board: Uuid,
        query: &TableViewQuery,
        item: Uuid,
    ) -> Result<TableWindow, EditError> {
        let (window, _): (TableWindow, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/main-table/window/0/1?item={item}"),
            Some(serde_json::to_value(query).map_err(|_| EditError::InvalidDraft)?),
        )?;
        let window = window.checked_projected_item(item)?;
        let offset = window.offset;
        window.checked_view(offset, 1)
    }
    pub fn read_table_group_selection(
        &self,
        board: Uuid,
        query: &TableViewQuery,
        group: &str,
    ) -> Result<GroupSelection, EditError> {
        let (selection, _): (GroupSelection, _) = self.gql_as(
            "POST",
            &format!(
                "/navigation/boards/{board}/main-table/group-selection?group={}",
                crate::encode_query(group)
            ),
            Some(serde_json::to_value(query).map_err(|_| EditError::InvalidDraft)?),
        )?;
        selection.checked_view(group)
    }
    pub fn read_table_range_selection(
        &self,
        board: Uuid,
        query: &TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> Result<RangeSelection, EditError> {
        let (selection,_): (RangeSelection,_) = self.gql_as("POST",&format!("/navigation/boards/{board}/main-table/range-selection?anchor={anchor}&target={target}"),Some(serde_json::to_value(query).map_err(|_|EditError::InvalidDraft)?))?;
        selection.checked_view(anchor, target)
    }
    /// Append roots in request order using the shared batch operation. Submit once;
    /// an uncertain acknowledgment requires an authorized read before another write.
    pub fn move_main_table_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        group: &str,
        board_revision: i64,
        items: &[(Uuid, i64)],
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Selection {
                operation,
                board_revision,
                items: items.to_vec(),
                action: SelectionAction::Move(group.into()),
            },
        )
    }

    /// Native selected-board create. Never replay automatically after a failed acknowledgment.
    pub fn create_main_table_item(
        &self,
        board: Uuid,
        group: &str,
        id: Uuid,
        title: &str,
    ) -> Result<SavedItem, EditError> {
        self.create_main_table_item_under(board, group, id, title, None)
    }

    fn create_main_table_item_under(
        &self,
        board: Uuid,
        group: &str,
        id: Uuid,
        title: &str,
        parent: Option<Uuid>,
    ) -> Result<SavedItem, EditError> {
        #[derive(Deserialize)]
        struct Created {
            group_id: String,
            #[serde(flatten)]
            item: SavedItem,
        }
        let command = TableCommand::Create {
            id,
            group: group.into(),
            title: title.into(),
            parent,
        };
        let (saved, _): (Created, _) = self.gql_as(
            "POST",
            &format!("/navigation/boards/{board}/main-table/items"),
            Some(command.body()),
        )?;
        if saved.group_id.is_empty()
            || saved.item.id != id
            || saved.item.revision < 1
            || saved.item.parent_item_id != parent
        {
            return Err(EditError::Transport);
        }
        Ok(saved.item)
    }

    pub fn rename_main_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        edit: &NameEdit,
    ) -> Result<SavedItem, EditError> {
        let (saved, _): (SavedItem, _) = self.gql_as(
            "PUT",
            &format!("/navigation/boards/{board}/main-table/items/{item}/name"),
            Some(serde_json::to_value(edit).map_err(|_| EditError::InvalidDraft)?),
        )?;
        if saved.id != item || saved.revision < edit.revision || saved.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    /// Read one accepted row through the ordinary authorized route. The realtime
    /// feed names the row; it never carries the row's content itself.
    pub fn read_main_table_item(&self, board: Uuid, item: Uuid) -> Result<SavedItem, EditError> {
        let (saved, _): (SavedItem, _) = self.gql_as(
            "GET",
            &format!("/navigation/events/items/{board}/{item}"),
            None,
        )?;
        if saved.id != item || saved.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn read_main_table(&self, board: Uuid) -> Result<MainTableRead, EditError> {
        let (groups, meta): (Vec<MainTableGroup>, _) = self.gql_as(
            "GET",
            &format!("/navigation/boards/{board}/main-table"),
            None,
        )?;
        MainTableRead::from_response(
            groups,
            meta.board_revision()?,
            meta.view_revision()?,
            meta.editable,
            meta.manageable,
        )
    }

    pub fn read_main_table_structure(&self, board: Uuid) -> Result<MainTableRead, EditError> {
        self.read_main_table_structure_with_search(board, "")
    }

    pub fn read_main_table_structure_with_search(
        &self,
        board: Uuid,
        search: &str,
    ) -> Result<MainTableRead, EditError> {
        self.read_main_table_structure_with_filters(board, search, &ViewFilters::default())
    }

    pub fn read_main_table_structure_with_filters(
        &self,
        board: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> Result<MainTableRead, EditError> {
        let (groups, meta): (Vec<MainTableGroup>, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/boards/{board}/main-table/structure?{}",
                filters.main_table_query(search),
            ),
            None,
        )?;
        Ok(MainTableRead::from_structure_response(
            groups,
            meta.board_revision()?,
            meta.view_revision()?,
            meta.editable,
            meta.manageable,
        )?
        .with_search_revision(meta.search_revision))
    }

    pub fn read_main_table_window(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
    ) -> Result<TableWindow, EditError> {
        self.read_main_table_window_with_search(board, offset, limit, "")
    }

    pub fn read_main_table_window_with_search(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
    ) -> Result<TableWindow, EditError> {
        self.read_main_table_window_with_filters(
            board,
            offset,
            limit,
            search,
            &ViewFilters::default(),
        )
    }

    pub fn read_main_table_window_with_filters(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
        filters: &ViewFilters,
    ) -> Result<TableWindow, EditError> {
        let (window, _): (TableWindow, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/boards/{board}/main-table/window/{offset}/{limit}?{}",
                filters.main_table_query(search),
            ),
            None,
        )?;
        window.checked(offset, limit)
    }

    pub fn read_projected_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> Result<TableWindow, EditError> {
        let (window, _): (TableWindow, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/boards/{board}/main-table/window/0/1?{}&item={item}",
                filters.main_table_query(search),
            ),
            None,
        )?;
        window.checked_projected_item(item)
    }

    pub fn read_group_selection(
        &self,
        board: Uuid,
        group: &str,
        search: &str,
    ) -> Result<GroupSelection, EditError> {
        let (selection, _): (GroupSelection, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/boards/{board}/main-table/group-selection?group={}&search={}",
                crate::encode_query(group),
                crate::encode_query(search),
            ),
            None,
        )?;
        selection.checked(group, search)
    }

    pub fn read_range_selection(
        &self,
        board: Uuid,
        anchor: Uuid,
        target: Uuid,
        search: &str,
    ) -> Result<RangeSelection, EditError> {
        let (selection, _): (RangeSelection, _) = self.gql_as(
            "GET",
            &format!(
                "/navigation/boards/{board}/main-table/range-selection?anchor={anchor}&target={target}&search={}",
                crate::encode_query(search),
            ),
            None,
        )?;
        selection.checked(anchor, target, search)
    }

    /// Submit once. A lost acknowledgment must be recovered by reading, not replaying.
    pub fn set_main_table_fold(
        &self,
        board: Uuid,
        view_revision: i64,
        ids: &[String],
        collapsed: bool,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Fold {
                view_revision,
                ids: ids.to_vec(),
                collapsed,
            },
        )
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    fn projected_window_without_status_values() -> TableWindow {
        serde_json::from_value(serde_json::json!({
            "offset": 0,
            "board_revision": 7,
            "view_revision": 2,
            "search_revision": Uuid::from_u128(30),
            "items": [{"id": Uuid::from_u128(10), "title": "Review", "revision": 3, "group_id": "main"}],
            "columns": {
                "actor_id": Uuid::from_u128(1),
                "user_presentation": {"revision":1, "date_format":"day_first", "time_format":"twenty_four_hour"},
                "board_revision": 7,
                "can_manage": true,
                "columns": [{"id":Uuid::from_u128(20), "title":"Status", "kind":"status", "position":0, "width":160, "revision":1}],
                "cells": []
            },
            "status": null
        })).unwrap()
    }

    #[test]
    fn projected_page_can_keep_a_hidden_status_definition_without_its_values() {
        let window = projected_window_without_status_values().checked_view(0, 48);
        assert!(window.is_ok());
        let window = window.unwrap();
        assert_eq!(window.items[0].title, "Review");
        assert_eq!(window.columns.columns[0].title, "Status");
        assert!(window.columns.cells.is_empty());
        assert!(window.status.is_none());
    }

    #[test]
    fn projected_visible_status_still_requires_its_matching_compatibility_values() {
        let mut window = projected_window_without_status_values();
        window.columns.cells.push(TypedCell {
            column_id: Uuid::from_u128(20),
            item_id: Uuid::from_u128(10),
            revision: 3,
            value: CellValue::Status(None),
        });
        assert!(matches!(
            window.clone().checked_view(0, 48),
            Err(EditError::Transport)
        ));
        window.status = Some(StatusTable {
            column_id: Uuid::from_u128(20),
            title: "Status".into(),
            choices: Vec::new(),
            cells: vec![StatusCell {
                item_id: Uuid::from_u128(10),
                revision: 3,
                value: None,
            }],
        });
        assert!(window.checked_view(0, 48).is_ok());
    }

    #[test]
    fn unprojected_page_still_requires_status_values_for_a_status_definition() {
        let mut window = projected_window_without_status_values();
        window.search_revision = None;
        assert!(matches!(window.checked(0, 48), Err(EditError::Transport)));
    }

    #[test]
    fn projected_item_move_requires_the_two_exact_group_count_changes() {
        let group = |id: &str, count| -> MainTableGroup {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": id,
                "colour": "#234567",
                "revision": 1,
                "collapsed": false,
                "item_count": count,
                "items": [],
            }))
            .unwrap()
        };
        let snapshot = |counts: [usize; 3], stamp| {
            MainTableRead::from_structure_response(
                ["before", "other", "after"]
                    .into_iter()
                    .zip(counts)
                    .map(|(id, count)| group(id, count))
                    .collect(),
                7,
                3,
                true,
                true,
            )
            .unwrap()
            .with_search_revision(Some(Uuid::from_u128(stamp)))
        };
        let item = SavedItem {
            parent_item_id: None,
            group_id: None,
            id: Uuid::from_u128(1),
            title: "Moved".into(),
            revision: 4,
            update_count: 0,
        };
        let sibling = SavedItem {
            parent_item_id: None,
            group_id: None,
            id: Uuid::from_u128(2),
            title: "Sibling".into(),
            revision: 2,
            update_count: 0,
        };
        let mut read = snapshot([2, 1, 2], 10);
        read.replace_loaded_items("before", vec![item.clone()]);
        read.replace_loaded_items("other", vec![sibling.clone()]);
        let next = snapshot([1, 1, 3], 11);
        let stale = SavedItem {
            parent_item_id: None,
            group_id: None,
            revision: 3,
            ..item.clone()
        };
        assert!(!read.accept_projected_item_move(&next, "before", "after", &stale));
        assert!(!read.accept_projected_item_move(
            &snapshot([1, 2, 3], 11),
            "before",
            "after",
            &item
        ));
        assert_eq!(read.groups()[0].items(), std::slice::from_ref(&item));
        assert!(read.accept_projected_item_move(&next, "before", "after", &item));
        assert_eq!(read.groups()[0].item_count(), 1);
        assert!(read.groups()[0].items().is_empty());
        assert_eq!(read.groups()[1].items(), [sibling]);
        assert_eq!(read.groups()[2].item_count(), 3);
        assert_eq!(read.groups()[2].items(), [item]);
        assert_eq!(read.search_revision(), next.search_revision());
    }

    #[test]
    fn range_selection_requires_both_ordered_endpoints_and_matching_search_scope() {
        let first = Uuid::from_u128(59);
        let last = Uuid::from_u128(61);
        let selection = RangeSelection {
            anchor_id: last,
            target_id: first,
            board_revision: 1,
            view_revision: 1,
            search_revision: Some(Uuid::from_u128(12)),
            items: [first, last]
                .into_iter()
                .map(|id| SavedItem {
                    parent_item_id: None,
                    group_id: None,
                    id,
                    title: "Review".into(),
                    revision: 1,
                    update_count: 0,
                })
                .collect(),
            groups: Vec::new(),
        };
        assert_eq!(
            selection
                .clone()
                .checked(last, first, "review")
                .unwrap()
                .items,
            selection.items,
        );
        assert!(selection.clone().checked(last, first, "").is_err());
        let mut duplicate = selection.clone();
        duplicate.items.insert(1, selection.items[0].clone());
        assert!(duplicate.checked(last, first, "review").is_err());
        let mut incomplete = selection;
        incomplete.items.pop();
        assert!(incomplete.checked(last, first, "review").is_err());
    }

    #[test]
    fn range_groups_cover_each_selected_item_in_a_unique_touched_group() {
        let first = Uuid::from_u128(3);
        let last = Uuid::from_u128(4);
        let outside = Uuid::from_u128(5);
        let group = |id: &str, item_ids| RangeSelectionGroup {
            group_id: id.into(),
            item_ids,
        };
        let selection = RangeSelection {
            anchor_id: first,
            target_id: last,
            board_revision: 1,
            view_revision: 1,
            search_revision: None,
            items: [first, last]
                .into_iter()
                .map(|id| SavedItem {
                    parent_item_id: None,
                    group_id: None,
                    id,
                    title: "Review".into(),
                    revision: 1,
                    update_count: 0,
                })
                .collect(),
            groups: vec![
                group("first", vec![outside, first]),
                group("last", vec![last]),
            ],
        };
        assert!(selection.clone().checked(first, last, "").is_ok());
        for groups in [
            vec![group("missing endpoint", vec![first])],
            vec![
                group("one", vec![first, last]),
                group("unrelated", vec![outside]),
            ],
            vec![group("same", vec![first]), group("same", vec![last])],
            vec![
                group("first", vec![outside, first]),
                group("last", vec![outside, last]),
            ],
            vec![group("one", vec![first, last, Uuid::nil()])],
            vec![group(" ", vec![first, last])],
        ] {
            assert!(matches!(
                RangeSelection {
                    groups,
                    ..selection.clone()
                }
                .checked(first, last, ""),
                Err(EditError::Transport)
            ));
        }
    }

    #[test]
    fn group_selection_checks_identity_order_and_search_revision() {
        let first = SavedItem {
            parent_item_id: None,
            group_id: None,
            id: Uuid::from_u128(7),
            title: "Same title".into(),
            revision: 2,
            update_count: 0,
        };
        let last = SavedItem {
            parent_item_id: None,
            group_id: None,
            id: Uuid::from_u128(3),
            ..first.clone()
        };
        let selection = GroupSelection {
            group_id: "group".into(),
            board_revision: 1,
            view_revision: 1,
            search_revision: None,
            items: vec![first.clone(), last.clone()],
        };
        assert_eq!(
            selection.clone().checked("group", " ").unwrap().items,
            [first.clone(), last]
        );
        for (group, search) in [("other group", ""), ("group", "term")] {
            assert!(matches!(
                selection.clone().checked(group, search),
                Err(EditError::Transport)
            ));
        }
        let stamped = GroupSelection {
            search_revision: Some(Uuid::from_u128(31)),
            ..selection
        };
        assert!(stamped.clone().checked("group", "term").is_ok());
        assert!(matches!(
            stamped.clone().checked("group", ""),
            Err(EditError::Transport)
        ));
        let duplicate = GroupSelection {
            items: vec![first.clone(), first],
            ..stamped
        };
        assert!(matches!(
            duplicate.checked("group", "term"),
            Err(EditError::Transport)
        ));
    }

    #[test]
    fn scoped_name_snapshot_keeps_duplicate_titles_order_and_revisions() {
        let rows = vec![
            SavedItem {
                parent_item_id: None,
                group_id: None,
                id: Uuid::from_u128(59),
                title: "Review".into(),
                revision: 3,
                update_count: 0,
            },
            SavedItem {
                parent_item_id: None,
                group_id: None,
                id: Uuid::from_u128(61),
                title: "Review".into(),
                revision: 7,
                update_count: 0,
            },
        ];
        let read = MainTableRead::from_flat_response(rows.clone(), true).unwrap();
        assert_eq!(read.groups()[0].items(), rows.as_slice());
        assert!(read.is_editable());
        assert!(read.is_name_only());
        assert!(!read.is_manageable());
    }

    #[test]
    fn revision_requires_one_positive_header() {
        use ureq::http::{HeaderMap, HeaderValue};
        let key = "boardcraft-view-revision";
        let mut headers = HeaderMap::new();
        assert_eq!(revision(&headers, key), Err(EditError::Transport));
        for value in ["0", "-1", "unknown"] {
            headers.insert(key, HeaderValue::from_static(value));
            assert_eq!(revision(&headers, key), Err(EditError::Transport));
        }
        headers.insert(key, HeaderValue::from_static("2"));
        assert_eq!(revision(&headers, key), Ok(2));
        headers.append(key, HeaderValue::from_static("2"));
        assert_eq!(revision(&headers, key), Err(EditError::Transport));
    }
}
