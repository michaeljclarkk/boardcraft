use super::*;
use boardcraft_client::*;
use gpui_kit::{
    TestAppContext,
    test::{TestQueryExt, TestWindowExt},
};
use serde_json::json;
use std::{
    cell::Cell,
    hash::{Hash, Hasher},
};

fn failed<T: 'static>() -> session::BoardFuture<T> {
    Box::pin(async { Err(EditError::Transport) })
}

// Explicit server snapshots exercise the controls and request identity; SQL rules
// have their own tests and are deliberately not implemented by this fixture.
struct Board {
    saved: RefCell<SavedView>,
    columns: ColumnTable,
    rows: Vec<SavedItem>,
    groups: Vec<TableViewGroup>,
    reads: RefCell<Vec<TableViewQuery>>,
    pages: RefCell<Vec<(TableViewQuery, usize)>>,
    selections: RefCell<Vec<(TableViewQuery, String)>>,
    ranges: RefCell<Vec<TableViewQuery>>,
    saves: RefCell<Vec<SaveVisualView>>,
    journals: RefCell<BTreeMap<String, String>>,
    unavailable: Cell<bool>,
    reject_save: Cell<bool>,
}
impl Board {
    fn new(count: usize, derived: bool) -> Rc<Self> {
        let settings: ViewSettings = serde_json::from_value(json!({"group_by_column_id":derived.then(||Uuid::from_u128(500)),"show_empty_groups":true})).unwrap();
        let saved = serde_json::from_value(json!({"id":Uuid::from_u128(990),"board_id":Uuid::from_u128(201),"name":"Main table","filter":"","shared":true,"kind":"table","settings":settings,"revision":1,"is_main":true,"owner":Uuid::from_u128(700)})).unwrap();
        let mut columns = crate::groups::columns::tests::snapshot(160);
        columns.columns[1].kind = ColumnKind::Number;
        columns.columns[1].title = "Capacity".into();
        columns.cells.clear();
        let rows = (0..count)
            .map(|index| SavedItem {
                id: Uuid::from_u128(1000 + index as u128),
                title: format!("Venue {index}"),
                revision: 1,
                parent_item_id: None,
                group_id: Some("g-a".into()),
                update_count: 0,
            })
            .collect();
        let groups = if derived {
            vec![json!({"id":"$status:working","name":"Working on it","color":"#579bfc","total_count":count/2,"subitem_count":0,"source_group_id":null,"status_column_id":Uuid::from_u128(500),"status_label_id":"working"}),json!({"id":"$status:blank","name":"Blank","color":"#c4c4c4","total_count":count-count/2,"subitem_count":0,"source_group_id":null,"status_column_id":Uuid::from_u128(500),"status_label_id":null})]
        } else { vec![json!({"id":"g-a","name":"Venues","color":"#579bfc","total_count":count,"subitem_count":0,"source_group_id":"g-a","status_column_id":null,"status_label_id":null})] }.into_iter().map(|group|serde_json::from_value(group).unwrap()).collect();
        Rc::new(Self {
            saved: RefCell::new(saved),
            columns,
            rows,
            groups,
            reads: RefCell::new(vec![]),
            pages: RefCell::new(vec![]),
            selections: RefCell::new(vec![]),
            ranges: RefCell::new(vec![]),
            saves: RefCell::new(vec![]),
            journals: RefCell::new(BTreeMap::new()),
            unavailable: Cell::new(false),
            reject_save: Cell::new(false),
        })
    }
    fn layout(&self, query: &TableViewQuery) -> MainTableRead {
        let saved = self.saved.borrow().clone();
        let groups = serde_json::from_value(json!([{"id":"g-a","name":"Venues","colour":"#579bfc","revision":1,"collapsed":false,"item_count":self.rows.len(),"items":[]}])).unwrap();
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(query).unwrap().hash(&mut hash);
        saved.revision.hash(&mut hash);
        let summaries = self.groups.iter().map(|group|serde_json::from_value(json!({"group_id":group.id,"column_id":Uuid::from_u128(501),"label_id":null,"count":group.total_count,"start":null,"end":null,"value":"1234"})).unwrap()).collect();
        MainTableRead::from_structure_response(groups, 7, saved.revision, true, true)
            .unwrap()
            .with_view_definition(
                saved,
                self.groups.clone(),
                vec![],
                summaries,
                Uuid::from_u128(u128::from(hash.finish()) + 1),
            )
    }
    fn window(&self, query: &TableViewQuery, offset: usize, limit: usize) -> TableWindow {
        let layout = self.layout(query);
        let items: Vec<_> = self.rows.iter().skip(offset).take(limit).cloned().collect();
        let hidden = query
            .settings
            .as_ref()
            .or_else(|| {
                layout
                    .saved_view()
                    .and_then(|saved| saved.settings.as_ref())
            })
            .map(|settings| settings.hidden_column_ids.as_slice())
            .unwrap_or_default();
        let mut columns = self.columns.clone();
        columns.cells.retain(|cell| {
            items.iter().any(|item| item.id == cell.item_id)
                && !hidden.contains(&cell.column_id.to_string())
        });
        TableWindow {
            offset,
            board_revision: 7,
            view_revision: layout.view_revision(),
            search_revision: layout.search_revision(),
            items,
            columns,
            status: None,
        }
    }
}
impl crate::automation::AutomationTransport for Board {
    fn catalog(&self, _: Uuid) -> crate::automation::AutomationFuture<AutomationCatalog> {
        failed()
    }
    fn rules(
        &self,
        _: Uuid,
        _: bool,
        _: i64,
    ) -> crate::automation::AutomationFuture<Vec<AutomationRule>> {
        failed()
    }
    fn history(
        &self,
        _: Uuid,
        _: Option<String>,
        _: i64,
    ) -> crate::automation::AutomationFuture<AutomationHistory> {
        failed()
    }
    fn save(
        &self,
        _: Uuid,
        _: SaveAutomationRule,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        failed()
    }
    fn set_enabled(
        &self,
        _: Uuid,
        _: String,
        _: i64,
        _: bool,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        failed()
    }
    fn set_archived(
        &self,
        _: Uuid,
        _: String,
        _: i64,
        _: bool,
    ) -> crate::automation::AutomationFuture<AutomationRule> {
        failed()
    }
}
impl session::BoardTransport for Board {
    fn table(&self, _: Uuid) -> session::BoardFuture<MainTableRead> {
        failed()
    }
    fn command(&self, _: Uuid, _: TableCommand) -> session::BoardFuture<()> {
        failed()
    }
    fn recovery(&self, _: Uuid, _: RecoveryRequest) -> session::BoardFuture<ArchiveRead> {
        failed()
    }
    fn name_for_retry(&self, _: Uuid, _: Uuid) -> session::BoardFuture<SavedItem> {
        failed()
    }
    fn rename(&self, _: Uuid, _: Uuid, _: NameEdit) -> session::BoardFuture<SavedItem> {
        failed()
    }
    fn read_status(&self, _: Uuid) -> session::BoardFuture<StatusTable> {
        failed()
    }
    fn set_status(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        _: StatusEdit,
    ) -> session::BoardFuture<StatusCell> {
        failed()
    }
    fn read_status_labels(&self, _: Uuid, _: Uuid) -> session::BoardFuture<StatusLabels> {
        failed()
    }
    fn save_status_label(
        &self,
        _: Uuid,
        _: Uuid,
        _: String,
        _: StatusLabelEdit,
    ) -> session::BoardFuture<SavedStatusLabel> {
        failed()
    }
    fn column_structure(&self, _: Uuid) -> session::BoardFuture<Option<ColumnTable>> {
        let mut columns = self.columns.clone();
        columns.cells.clear();
        Box::pin(async move { Ok(Some(columns)) })
    }
    fn read_table_structure(
        &self,
        _: Uuid,
        query: TableViewQuery,
    ) -> session::BoardFuture<MainTableRead> {
        self.reads.borrow_mut().push(query.clone());
        let result = if self.unavailable.get() {
            Err(EditError::Transport)
        } else {
            Ok(self.layout(&query))
        };
        Box::pin(async move { result })
    }
    fn read_table_window(
        &self,
        _: Uuid,
        query: TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> session::BoardFuture<TableWindow> {
        self.pages.borrow_mut().push((query.clone(), offset));
        let row = self.window(&query, offset, limit);
        Box::pin(async move { Ok(row) })
    }
    fn read_projected_table_item(
        &self,
        _: Uuid,
        query: TableViewQuery,
        item: Uuid,
    ) -> session::BoardFuture<TableWindow> {
        let offset = self.rows.iter().position(|row| row.id == item).unwrap();
        let row = self.window(&query, offset, 1);
        Box::pin(async move { Ok(row) })
    }
    fn read_table_group_selection(
        &self,
        _: Uuid,
        query: TableViewQuery,
        group: String,
    ) -> session::BoardFuture<GroupSelection> {
        self.selections
            .borrow_mut()
            .push((query.clone(), group.clone()));
        let layout = self.layout(&query);
        let selected = GroupSelection {
            group_id: group.clone(),
            board_revision: 7,
            view_revision: layout.view_revision(),
            search_revision: layout.search_revision(),
            items: if group == "$status:working" {
                self.rows[..self.rows.len() / 2].to_vec()
            } else if group == "$status:blank" {
                self.rows[self.rows.len() / 2..].to_vec()
            } else {
                self.rows.clone()
            },
        };
        Box::pin(async move { Ok(selected) })
    }
    fn read_table_range_selection(
        &self,
        _: Uuid,
        query: TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> session::BoardFuture<RangeSelection> {
        self.ranges.borrow_mut().push(query.clone());
        let layout = self.layout(&query);
        let selected = RangeSelection {
            anchor_id: anchor,
            target_id: target,
            board_revision: 7,
            view_revision: layout.view_revision(),
            search_revision: layout.search_revision(),
            items: self.rows.clone(),
            groups: vec![],
        };
        Box::pin(async move { Ok(selected) })
    }
    fn read_view_catalog(&self, _: Uuid) -> session::BoardFuture<ViewCatalog> {
        let saved = self.saved.borrow().clone();
        let catalog=serde_json::from_value(json!({"selected_view_id":saved.id,"views":[saved],"board_revision":7,"selection_revision":1})).unwrap();
        Box::pin(async move { Ok(catalog) })
    }
    fn read_view_facets(&self, _: Uuid, _: ViewFacetsQuery) -> session::BoardFuture<ViewFacets> {
        let mut facets = ViewFacets::default();
        facets.matched_items = self.rows.len();
        Box::pin(async move { Ok(facets) })
    }
    fn read_view_principals(
        &self,
        _: Uuid,
        _: Vec<String>,
    ) -> session::BoardFuture<Vec<ViewPrincipal>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn save_visual_view(&self, _: Uuid, input: SaveVisualView) -> session::BoardFuture<SavedView> {
        self.saves.borrow_mut().push(input.clone());
        let result =
            if self.reject_save.get() || input.expected_revision != self.saved.borrow().revision {
                Err(EditError::Conflict)
            } else {
                let mut saved = self.saved.borrow_mut();
                saved.settings = Some(input.settings);
                saved.revision += 1;
                Ok(saved.clone())
            };
        Box::pin(async move { result })
    }
    fn read_label_draft(&self, key: String) -> session::BoardFuture<Option<String>> {
        let value = self.journals.borrow().get(&key).cloned();
        Box::pin(async move { Ok(value) })
    }
    fn update_label_draft(
        &self,
        key: String,
        expected: Option<String>,
        wanted: Option<String>,
    ) -> session::BoardFuture<bool> {
        let mut values = self.journals.borrow_mut();
        let matches = values.get(&key) == expected.as_ref();
        if matches {
            if let Some(wanted) = wanted {
                values.insert(key, wanted);
            } else {
                values.remove(&key);
            }
        }
        Box::pin(async move { Ok(matches) })
    }
}
fn mount(
    cx: &mut TestAppContext,
    fixture: Rc<Board>,
) -> (gpui_kit::AnyWindowHandle, Entity<Table>) {
    let (window, table) = crate::groups::tests::visit_session_titles(
        cx,
        true,
        ["Old one", "Old two"],
        session::Session::new(fixture.clone()),
    );
    cx.update_window(window, |_, w, cx| {
        let query = TableViewQuery::saved(Some(fixture.saved.borrow().id));
        table.update(cx, |table, cx| {
            let mut structure = fixture.columns.clone();
            structure.cells.clear();
            assert!(table.accept_table_view(
                fixture.layout(&query),
                structure,
                Some(fixture.window(&query, 0, 48)),
                &query,
                w,
                cx
            ));
        });
    })
    .unwrap();
    cx.run_until_parked();
    (window, table)
}

#[gpui_kit::test]
fn table_view_create_reserves_only_the_entry_and_keeps_failed_input(cx: &mut TestAppContext) {
    let (window, table) = mount(cx, Board::new(102, false));
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.entries["g-a"]
                .input
                .update(cx, |input, cx| input.set_value("Draft", w, cx));
            table.create("g-a", w, cx);
            assert!(table.entries["g-a"].saving);
            assert!(!table.busy());
            table.external_change(
                ChangeEvent {
                    seq: 1,
                    board_id: table.board,
                    item_id: table.entries["g-a"].proposed,
                    kind: ChangeKind::ItemCreated,
                    cell: None,
                },
                w,
                cx,
            );
            assert!(table.search_task.is_none());
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let entry = &table.read(cx).entries["g-a"];
        assert!(!entry.saving && entry.uncertain);
        assert_eq!(entry.input.read(cx).value().as_str(), "Draft");
    });
}

#[gpui_kit::test]
fn table_view_bulk_events_keep_unrelated_editors_and_bound_reads(cx: &mut TestAppContext) {
    let (window, table) = mount(cx, Board::new(102, false));
    let mut fixture = Board::new(102, false);
    for row in &mut Rc::get_mut(&mut fixture).unwrap().rows[50..80] {
        row.revision += 1;
        row.title.push_str(" updated");
    }
    let untouched = fixture.rows[4].id;
    let editor = cx.read(|cx| table.read(cx).rows[&untouched].clone());
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.binding = session::Session::new(fixture.clone());
            for (seq, row) in fixture.rows[50..80].iter().enumerate() {
                table.external_change(
                    ChangeEvent {
                        seq: seq as u64 + 1,
                        board_id: table.board,
                        item_id: row.id,
                        kind: ChangeKind::ItemRenamed,
                        cell: None,
                    },
                    w,
                    cx,
                );
            }
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let table = table.read(cx);
        assert_eq!(table.rows[&untouched], editor);
        assert!(fixture.reads.borrow().len() <= 4);
        assert_eq!(
            &table.presented_groups()[0].items()[50..80],
            &fixture.rows[50..80]
        );
        assert!(!table.search_failed && !table.pending);
    });
}

#[gpui_kit::test]
fn table_view_cell_save_and_live_event_keep_deep_page(cx: &mut TestAppContext) {
    let mut fixture = Board::new(102, true);
    let board = Rc::get_mut(&mut fixture).unwrap();
    board.rows[63].revision = 2;
    let saved = TypedCell {
        column_id: Uuid::from_u128(501),
        item_id: board.rows[63].id,
        revision: 2,
        value: CellValue::Number(Some("42".into())),
    };
    board.columns.cells.push(saved.clone());
    let mut initial = Board::new(102, true);
    Rc::get_mut(&mut initial)
        .unwrap()
        .columns
        .cells
        .push(TypedCell {
            revision: 1,
            value: CellValue::Number(None),
            ..saved.clone()
        });
    let (window, table) = mount(cx, initial);
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| {
            assert_eq!(table.loaded_item(63), Some(saved.item_id));
            table.binding = session::Session::new(fixture.clone());
            fixture.pages.borrow_mut().clear();
            table.accept_cell_save(saved.clone(), w, cx);
            table.external_change(
                ChangeEvent {
                    cell: None,
                    seq: 1,
                    board_id: table.board,
                    item_id: saved.item_id,
                    kind: ChangeKind::CellChanged,
                },
                w,
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let table = table.read(cx);
        assert!(fixture.pages.borrow().is_empty());
        assert_eq!(table.loaded_item(80), Some(fixture.rows[80].id));
        let row = table
            .presented_groups()
            .iter()
            .flat_map(|g| g.items())
            .find(|row| row.id == saved.item_id)
            .unwrap();
        assert_eq!(row.revision, 2);
        assert!(!table.reconcile && !table.pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn table_view_link_burst_keeps_rows_and_coalesces_reads(cx: &mut TestAppContext) {
    use crate::groups::connections::ConnectionEvent;
    let mut fixture = Board::new(102, false);
    let board = Rc::get_mut(&mut fixture).unwrap();
    let item = board.rows[63].id;
    let column = board.columns.columns[1].id;
    board.columns.columns[1].kind = ColumnKind::ConnectBoards;
    board.columns.cells.push(TypedCell {
        column_id: column,
        item_id: item,
        revision: 1,
        value: CellValue::ConnectBoards(ConnectionCell::new(1, 1, vec![], 0, false)),
    });
    let (window, table) = mount(cx, fixture.clone());
    cx.update_window(window, |_, _, cx| {
        table.update(cx, |table, cx| {
            assert_eq!(table.loaded_item(63), Some(item));
            fixture.pages.borrow_mut().clear();
            fixture.reads.borrow_mut().clear();
            let picker = &table.columns.connections[&(column, item)];
            picker.update(cx, |_, cx| {
                for _ in 0..8 {
                    cx.emit(ConnectionEvent::Changed);
                }
                cx.notify();
            });
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let table = table.read(cx);
        assert_eq!(fixture.reads.borrow().len(), 2);
        assert!(fixture.pages.borrow().is_empty());
        assert_eq!(table.loaded_item(80), Some(fixture.rows[80].id));
        assert!(!table.columns.refresh_needed && !table.reconcile && !table.pending);
    })
    .unwrap();
}

#[gpui_kit::test]
fn table_view_reprojection_stages_the_visible_page(cx: &mut TestAppContext) {
    let fixture = Board::new(120, false);
    let (window, table) = mount(cx, fixture.clone());
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.observe_visible_ordinals(65..82, w, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| {
            assert_eq!(table.loaded_item(70), Some(fixture.rows[70].id));
            fixture.pages.borrow_mut().clear();
            table.project_table_view(w, cx);
            assert_eq!(table.loaded_item(70), Some(fixture.rows[70].id));
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(table.read(cx).loaded_item(70), Some(fixture.rows[70].id));
        assert!(fixture.pages.borrow().iter().any(|(_, page)| *page == 48));
    });
}

#[gpui_kit::test]
fn table_view_revealing_a_column_fetches_its_values_from_a_new_page(cx: &mut TestAppContext) {
    let mut fixture = Board::new(2, false);
    let column = Uuid::from_u128(501);
    let item = Uuid::from_u128(1000);
    Rc::get_mut(&mut fixture)
        .unwrap()
        .columns
        .cells
        .push(TypedCell {
            column_id: column,
            item_id: item,
            revision: 1,
            value: CellValue::Number(Some("42".into())),
        });
    fixture
        .saved
        .borrow_mut()
        .settings
        .as_mut()
        .unwrap()
        .hidden_column_ids
        .push(column.to_string());
    let (window, table) = mount(cx, fixture.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        let table = table.read(cx);
        assert!(
            table
                .columns
                .accepted
                .as_ref()
                .unwrap()
                .columns
                .iter()
                .any(|value| value.id == column)
        );
        assert!(table.accepted_value(column, item).is_none());
        assert!(w.try_find(format!("text-cell-{column}-{item}")).is_none());
        w.click("map-toolbar-columns", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find(format!("map-show-column-{column}")).checked(),
            Some(false)
        );
        w.click(format!("map-show-column-{column}"), cx);
    })
    .unwrap();
    cx.background_executor
        .advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    assert!(fixture.pages.borrow().iter().any(|(query, offset)| {
        *offset == 0
            && query
                .settings
                .as_ref()
                .is_some_and(|settings| !settings.hidden_column_ids.contains(&column.to_string()))
    }));
    cx.update_window(window, |_, w, cx| {
        let table = table.read(cx);
        assert_eq!(
            table.accepted_value(column, item).unwrap().value.content(),
            Some("42")
        );
        assert!(
            table
                .columns
                .accepted
                .as_ref()
                .unwrap()
                .columns
                .iter()
                .any(|value| value.id == column)
        );
        assert_eq!(
            table
                .accepted_table_query
                .as_ref()
                .unwrap()
                .settings
                .as_ref()
                .unwrap()
                .hidden_column_ids,
            Vec::<String>::new()
        );
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.find(format!("text-cell-{column}-{item}")).visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn table_view_header_sort_retains_one_original_revision_and_saves_without_transient_search(
    cx: &mut TestAppContext,
) {
    let fixture = Board::new(2, false);
    let (window, table) = mount(cx, fixture.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("table-sort-g-a-$name", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(screen.read(cx).draft.as_ref().unwrap().revision, 1);
        assert!(fixture.journals.borrow().is_empty());
        w.click("map-toolbar-sort", cx);
        w.render_frame(cx);
        assert!(w.find("map-settings-save").visible());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        fixture
            .journals
            .borrow()
            .values()
            .any(|raw| raw.contains("sorts"))
    );
    cx.update_window(window, |_, w, cx| {
        w.press("escape", cx);
        table.update(cx, |table, cx| {
            table
                .search
                .update(cx, |input, cx| input.set_value("personal query", w, cx));
            table.search_changed(w, cx);
        });
    })
    .unwrap();
    cx.background_executor
        .advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("table-sort-save-g-a-$name", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(fixture.saves.borrow().len(), 1);
    assert_eq!(fixture.saves.borrow()[0].expected_revision, 1);
    assert_eq!(fixture.saves.borrow()[0].settings.search, "");
    assert_eq!(
        fixture.saves.borrow()[0].settings.sorts[0].column_id,
        "$name"
    );
    cx.read(|cx| {
        assert_eq!(
            table
                .read(cx)
                .table_view_query(cx)
                .unwrap()
                .settings
                .unwrap()
                .search,
            "personal query"
        );
        assert!(
            table
                .read(cx)
                .map_view
                .as_ref()
                .unwrap()
                .read(cx)
                .draft
                .is_none()
        );
    });
}

#[gpui_kit::test]
fn table_view_derived_pages_keep_physical_identity_and_authoritative_footer(
    cx: &mut TestAppContext,
) {
    let fixture = Board::new(102, true);
    let (window, table) = mount(cx, fixture.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("add-input-$status:working").is_none());
        assert!(!table.read(cx).table_manual_order(cx));
        w.click("map-toolbar-groups", cx);
        w.render_frame(cx);
        assert_eq!(
            w.find("map-settings-count").label(),
            Some("Showing 102 items")
        );
        w.press("escape", cx);
        w.render_frame(cx);
        w.click("check-group-$status:working", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(table.read(cx).selection.len(), 51);
        w.click("group-menu-$status:working", cx);
        w.render_frame(cx);
        assert!(w.find_all_by_label("Rename group").is_empty());
        w.press("escape", cx);
        w.click("clear-selected", cx);
        w.click(format!("check-{}", Uuid::from_u128(1000)), cx);
        w.scroll(
            "content-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-100000.))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find(format!("row-{}", Uuid::from_u128(1101))).visible());
        assert_eq!(
            w.find(format!(
                "number-total-$status:blank-{}",
                Uuid::from_u128(501)
            ))
            .label(),
            Some("1234")
        );
        w.click_with_modifiers(
            format!("check-{}", Uuid::from_u128(1101)),
            gpui_kit::Modifiers::shift(),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        fixture.selections.borrow()[0].0.view_id,
        Some(Uuid::from_u128(990))
    );
    assert_eq!(fixture.selections.borrow()[0].1, "$status:working");
    assert_eq!(
        fixture.ranges.borrow()[0].view_id,
        Some(Uuid::from_u128(990))
    );
    assert!(
        fixture
            .pages
            .borrow()
            .iter()
            .any(|(_, offset)| *offset >= 48)
    );
    cx.read(|cx| {
        assert_eq!(table.read(cx).selection.len(), 102);
        assert!(
            table
                .read(cx)
                .selection_records
                .values()
                .all(|row| row.group_id.as_deref() == Some("g-a"))
        );
    });
}

#[gpui_kit::test]
fn table_view_peer_recovery_preserves_dirty_settings_and_retry_keeps_accepted_rows(
    cx: &mut TestAppContext,
) {
    let fixture = Board::new(2, false);
    let (window, table) = mount(cx, fixture.clone());
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        w.click("map-toolbar-columns", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("map-settings-count").label(),
            Some("Showing 2 items")
        );
        w.click(format!("map-show-column-{}", Uuid::from_u128(501)), cx);
    })
    .unwrap();
    cx.background_executor
        .advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    let mut peer = fixture.saved.borrow().clone();
    peer.revision = 2;
    peer.settings
        .as_mut()
        .unwrap()
        .column_widths
        .push(ViewColumnWidth::new("$name", 240));
    *fixture.saved.borrow_mut() = peer;
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| table.reload(w, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert_eq!(
            w.find("map-settings-count").label(),
            Some("Showing 2 items")
        );
        assert!(w.find("map-settings-review").visible());
        assert_eq!(w.find("map-settings-save").disabled(), Some(true));
        let screen = table.read(cx).map_view.clone().unwrap();
        assert_eq!(screen.read(cx).view.revision, 2);
        assert_eq!(screen.read(cx).draft.as_ref().unwrap().revision, 1);
        assert!(
            screen
                .read(cx)
                .draft
                .as_ref()
                .unwrap()
                .settings
                .hidden_column_ids
                .contains(&Uuid::from_u128(501).to_string())
        );
        w.click("map-settings-discard", cx);
    })
    .unwrap();
    cx.run_until_parked();
    fixture.unavailable.set(true);
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| table.reload(w, cx))
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("retry-board-search").visible());
        assert!(w.find(format!("row-{}", Uuid::from_u128(1000))).visible());
    })
    .unwrap();
    fixture.unavailable.set(false);
    cx.update_window(window, |_, w, cx| w.click("retry-board-search", cx))
        .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert!(!table.read(cx).search_failed));
}

#[gpui_kit::test]
fn table_view_mobile_flat_pan_pins_configured_name_and_settings_block_background_input(
    cx: &mut TestAppContext,
) {
    fn pan(w: &mut Window, y: Pixels, time: u64, cx: &mut App) {
        for (phase, x, dt) in [
            (TouchPhase::Started, 320., 0),
            (TouchPhase::Moved, 240., 25),
            (TouchPhase::Moved, 140., 50),
            (TouchPhase::Ended, 140., 75),
        ] {
            w.dispatch_event(
                gpui_kit::PlatformInput::Touch(gpui_kit::TouchEvent {
                    id: gpui_kit::TouchId(88),
                    phase,
                    position: gpui_kit::point(px(x), y),
                    predicted_position: None,
                    force: None,
                    timestamp: Some(Duration::from_millis(time + dt)),
                }),
                cx,
            );
            w.render_frame(cx);
        }
    }
    let mut fixture = Board::new(2, false);
    Rc::get_mut(&mut fixture).unwrap().columns.columns[1].width = 560;
    {
        let mut saved = fixture.saved.borrow_mut();
        let settings = saved.settings.as_mut().unwrap();
        settings.presentation = ViewPresentation::Flat;
        settings.column_widths = vec![
            ViewColumnWidth::new("$name", 240),
            ViewColumnWidth::new(Uuid::from_u128(501).to_string(), 560),
        ];
    }
    let (window, table) = mount(cx, fixture.clone());
    cx.simulate_window_resize(window, gpui_kit::size(px(390.), px(900.)));
    cx.update_window(window, |_, w, cx| {
        table.update(cx, |table, cx| {
            table.set_presentation(UiPresentation::Mobile, cx)
        });
        w.render_frame(cx);
        assert!(w.try_find("heading-$all").is_none());
        assert!(w.find("add-input-g-a").visible());
        let name = w.find("name-header-$all").bounds();
        let column = w
            .find(format!("column-header-$all-{}", Uuid::from_u128(500)))
            .bounds();
        pan(w, name.center().y, 0, cx);
        let frozen = w.find("name-header-$all").bounds();
        assert!((frozen.left() - name.left()).abs() < px(1.));
        assert!(
            w.find(format!("column-header-$all-{}", Uuid::from_u128(501)))
                .bounds()
                .left()
                < column.right() - px(40.)
        );
        assert!(table.read(cx).scroll.offset().x < px(0.));
        w.click("mobile-board-filters", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.find("map-native-settings-sheet").visible());
        assert!(w.try_find("map-find-dock-overlay").is_none());
        let before = table.read(cx).scroll.offset();
        pan(w, px(200.), 300, cx);
        assert_eq!(table.read(cx).scroll.offset(), before);
        w.press("escape", cx);
        w.render_frame(cx);
        assert_eq!(table.read(cx).scroll.offset(), before);
    })
    .unwrap();
}
