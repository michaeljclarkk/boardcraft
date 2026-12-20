//! Unavailable I/O for existing interaction tests that finish before a write.
use super::*;
#[cfg(test)]
use boardcraft_client::{ColumnKind, ExtractionSettings, FormulaSettings, StatusLabelRevisions};
use std::{cell::RefCell, collections::VecDeque};
#[derive(Default)]
struct Unavailable {
    table: Option<MainTableRead>,
    columns: Option<ColumnTable>,
    views: Option<Vec<SavedView>>,
    #[cfg(test)]
    view_selection: Cell<(Option<Uuid>, i64)>,
    map_report: Option<MapReport>,
    writes: Option<Rc<std::cell::Cell<usize>>>,
    buttons: Option<Rc<ButtonTestState>>,
    #[cfg(test)]
    item_window: Option<TableWindow>,
    #[cfg(test)]
    saved_window_cell: Option<TypedCell>,
    #[cfg(test)]
    later_window: Option<TableWindow>,
    #[cfg(test)]
    projected_text_removal: Option<(ViewFilters, SavedItem, TableWindow)>,
    #[cfg(test)]
    group_selection: Option<Result<GroupSelection, EditError>>,
    #[cfg(test)]
    range_selection: Option<Result<RangeSelection, EditError>>,
    #[cfg(test)]
    expected_search: Option<String>,
    #[cfg(test)]
    saved_view_projection: Option<(MainTableRead, Vec<TableWindow>)>,
    #[cfg(test)]
    same_board_move: Option<(Uuid, String)>,
    #[cfg(test)]
    root_audit: Option<RootAuditState>,
    #[cfg(test)]
    group_lifecycle: Option<(String, bool)>,
    #[cfg(test)]
    fold: Option<(Vec<String>, bool)>,
    #[cfg(test)]
    group_order: bool,
    #[cfg(test)]
    windowed_command: Option<(TableCommand, Result<(), EditError>)>,
    #[cfg(test)]
    windowed_status: Option<WindowedStatusTest>,
    #[cfg(test)]
    status_labels: RefCell<Vec<StatusLabels>>,
    #[cfg(test)]
    status_label_revisions: Cell<Option<StatusLabelRevisions>>,
    #[cfg(test)]
    selected_rows: Vec<SavedItem>,
    #[cfg(test)]
    formula_column: Option<FormulaColumnTestState>,
    #[cfg(test)]
    mirror: Option<MirrorTestState>,
    #[cfg(test)]
    time_tracking: Option<TimeTrackingTestState>,
    #[cfg(test)]
    dependency: Option<DependencyTestState>,
    #[cfg(test)]
    extraction: Option<ExtractionTestState>,
    #[cfg(test)]
    drafts: RefCell<HashMap<String, String>>,
}

#[cfg(test)]
struct WindowedStatusTest {
    writes: Rc<Cell<usize>>,
    last_operation: Option<Rc<Cell<Option<Uuid>>>>,
    completed: Cell<usize>,
    steps: Vec<WindowedStatusStep>,
    exact_row: Option<TableWindow>,
    bulk_windows: Vec<TableWindow>,
    bulk_groups: Vec<GroupSelection>,
}

#[cfg(test)]
type WindowedStatusStep = (
    (Uuid, Uuid, StatusEdit),
    Result<StatusCell, EditError>,
    TableWindow,
);

#[cfg(test)]
impl WindowedStatusTest {
    fn current(&self) -> &WindowedStatusStep {
        &self.steps[self.completed.get().saturating_sub(1)]
    }

    fn write(&self, column: Uuid, item: Uuid, edit: &StatusEdit) -> Result<StatusCell, EditError> {
        let ((expected_column, expected_item, expected_edit), result, _) =
            &self.steps[self.completed.get()];
        assert_eq!(
            (column, item, edit.revision),
            (*expected_column, *expected_item, expected_edit.revision)
        );
        assert_eq!(edit.value, expected_edit.value);
        if let Some(operation) = expected_edit.operation_id {
            assert_eq!(edit.operation_id, Some(operation));
        }
        if let Some(last_operation) = &self.last_operation {
            last_operation.set(edit.operation_id);
        }
        self.completed.set(self.completed.get() + 1);
        self.writes.set(self.writes.get() + 1);
        result.clone()
    }
}

#[cfg(test)]
struct ExtractionTestState {
    board: Uuid,
    item: Uuid,
    column: Uuid,
    expected: ExtractionSettings,
    columns: ColumnTable,
    runs: RefCell<VecDeque<Result<ExtractionResult, ExtractionError>>>,
    expected_save: SaveExtractedValue,
    saved: RefCell<Option<TypedCell>>,
    drafts: RefCell<HashMap<String, String>>,
}

#[cfg(test)]
struct DependencyTestState {
    board: Uuid,
    column: Uuid,
    item: Uuid,
    pages: Vec<ConnectionItemPage>,
    baselines: RefCell<VecDeque<ConnectionCell>>,
    save: Result<ConnectionCell, EditError>,
}

#[cfg(test)]
struct TimeTrackingTestState {
    history: RefCell<TrackedHistory>,
    changes: RefCell<VecDeque<(ChangeTimeSession, TimeSessionOutcome, TrackedHistory)>>,
    retry: Cell<Option<(boardcraft_client::TimeSessionAction, Uuid)>>,
}

#[cfg(test)]
struct MirrorTestState {
    choices: Vec<MirrorBoardChoice>,
    preview: ConnectionPreview,
    saved: TypedCell,
}
#[cfg(test)]
struct FormulaColumnTestState {
    accepted: ColumnTable,
    expected: FormulaSettings,
    saved: Cell<bool>,
}
#[cfg(test)]
struct RootAuditState {
    item: Uuid,
    archiving: bool,
    recovery: RefCell<Option<ArchiveRead>>,
    after_restore: Option<ArchiveRead>,
    restored: Cell<bool>,
}
pub(crate) struct ButtonTestState {
    pub(crate) click_ids: RefCell<Vec<Uuid>>,
    pub(crate) results: RefCell<VecDeque<Result<ButtonOutcome, EditError>>>,
}
#[cfg(test)]
impl ButtonTestState {
    pub(crate) fn new(results: impl IntoIterator<Item = Result<ButtonOutcome, EditError>>) -> Self {
        Self {
            click_ids: RefCell::new(Vec::new()),
            results: RefCell::new(results.into_iter().collect()),
        }
    }
}
fn unavailable<T: 'static>() -> BoardFuture<T> {
    Box::pin(async { Err(EditError::Transport) })
}
#[cfg(test)]
impl Unavailable {
    #[cfg(test)]
    fn fixture_catalog(&self, board: Uuid) -> Result<ViewCatalog, EditError> {
        let table = self.table.as_ref().ok_or(EditError::Transport)?;
        let mut views = self.views.clone().unwrap_or_default();
        if let Some(saved) = table.saved_view()
            && !views.iter().any(|view| view.id == saved.id)
        {
            views.push(saved.clone());
        }
        for view in &mut views {
            if view.board_id.is_nil() {
                view.board_id = board;
            }
        }
        if !views.iter().any(|view| view.is_main) {
            let mut main = Uuid::from_u128(board.as_u128().wrapping_add(1).max(1));
            while views.iter().any(|view| view.id == main) {
                main = Uuid::from_u128(main.as_u128().wrapping_add(1).max(1));
            }
            views.insert(0,serde_json::from_value(serde_json::json!({"id":main,"board_id":board,"name":"Main table","filter":"","shared":true,"owner":Uuid::nil(),"kind":"table","settings":{},"revision":1,"position":0,"is_main":true})).map_err(|_|EditError::Transport)?);
        }
        let selected = self
            .view_selection
            .get()
            .0
            .or_else(|| table.saved_view().map(|view| view.id))
            .filter(|id| views.iter().any(|view| view.id == *id))
            .unwrap_or_else(|| views.iter().find(|view| view.is_main).unwrap().id);
        serde_json::from_value::<ViewCatalog>(serde_json::json!({"views":views,"selected_view_id":selected,"board_revision":table.revision(),"selection_revision":self.view_selection.get().1})).map_err(|_|EditError::Transport)?.checked(board)
    }
    #[cfg(test)]
    fn fixture_view(&self, board: Uuid, query: &TableViewQuery) -> Result<SavedView, EditError> {
        let catalog = self.fixture_catalog(board)?;
        let id = query.view_id.unwrap_or(catalog.selected_view_id);
        catalog
            .views
            .into_iter()
            .find(|view| view.id == id)
            .ok_or(EditError::Missing)
    }
    #[cfg(test)]
    fn fixture_structure(
        mut read: MainTableRead,
        saved: SavedView,
        query: &TableViewQuery,
    ) -> MainTableRead {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (
            saved.id,
            saved.revision,
            read.revision(),
            serde_json::to_string(query).unwrap(),
        )
            .hash(&mut hash);
        let mut groups = Vec::new();
        let mut summaries = Vec::new();
        let mut rows = Vec::new();
        for group in read.groups() {
            (group.id(), group.item_count()).hash(&mut hash);
            for item in group.items() {
                (item.id, item.revision).hash(&mut hash);
            }
            groups.push(serde_json::from_value::<boardcraft_client::TableViewGroup>(serde_json::json!({"id":group.id(),"name":group.name(),"color":group.colour(),"total_count":group.root_count(),"subitem_count":group.subitem_count(),"source_group_id":group.id(),"status_column_id":null,"status_label_id":null})).unwrap());
            for summary in group.summaries().unwrap_or_default() {
                let mut summary = summary.clone();
                summary.group_id = Some(group.id().into());
                summaries.push(summary);
            }
            rows.push((
                group.id().to_owned(),
                group
                    .items()
                    .iter()
                    .cloned()
                    .map(|mut item| {
                        item.group_id = Some(group.id().into());
                        item
                    })
                    .collect(),
            ));
        }
        if !read.is_structure() && !read.is_name_only() {
            let descriptors = read.groups().iter().map(|group| {
                let summaries = group.summaries().map(|summaries| summaries.iter().map(|summary| {
                    serde_json::json!({"group_id":summary.group_id,"column_id":summary.column_id,
                        "label_id":summary.label_id,"count":summary.count,"start":summary.start,
                        "end":summary.end,"value":summary.value})
                }).collect::<Vec<_>>());
                serde_json::from_value(serde_json::json!({"id":group.id(),"name":group.name(),
                    "colour":group.colour(),"revision":group.revision(),"collapsed":group.is_collapsed(),
                    "item_count":group.item_count(),"subitem_count":group.subitem_count(),
                    "subitem_counts":group.items().iter().filter(|item| item.parent_item_id.is_none())
                        .filter_map(|item| { let count=group.subitem_count_for(item.id);
                            (count>0).then(||serde_json::json!({"item_id":item.id,"count":count})) })
                        .collect::<Vec<_>>(),"items":[],"summaries":summaries})).unwrap()
            }).collect();
            read = MainTableRead::from_structure_response(
                descriptors,
                read.revision(),
                read.view_revision(),
                read.is_editable(),
                read.is_manageable(),
            )
            .unwrap();
        } else {
            for (group, items) in rows {
                read.replace_loaded_items(&group, items);
            }
        }
        let fingerprint = Uuid::from_u128(u128::from(hash.finish()) + 1);
        let issues = saved.issues.clone();
        read.with_view_definition(saved, groups, issues, summaries, fingerprint)
    }
    #[cfg(test)]
    fn fixture_window(read: &MainTableRead, mut window: TableWindow) -> TableWindow {
        window.view_revision = read.view_revision();
        window.search_revision = read.search_revision();
        for (index, item) in window.items.iter_mut().enumerate() {
            if item.group_id.is_none() {
                let ordinal = window.offset + index;
                let mut start = 0;
                for group in read.groups() {
                    let end = start + group.item_count();
                    if (start..end).contains(&ordinal) {
                        item.group_id = Some(group.id().into());
                        break;
                    }
                    start = end;
                }
            }
        }
        window
    }
    fn matches_saved_view(&self, search: &str, filters: &ViewFilters) -> bool {
        self.views
            .iter()
            .flatten()
            .any(|view| view.filter.trim() == search && &view.filters == filters)
    }
}
impl AutomationTransport for Unavailable {
    fn catalog(&self, _: Uuid) -> AutomationFuture<AutomationCatalog> {
        unavailable()
    }
    fn rules(&self, _: Uuid, _: bool, _: i64) -> AutomationFuture<Vec<AutomationRule>> {
        unavailable()
    }
    fn history(&self, _: Uuid, _: Option<String>, _: i64) -> AutomationFuture<AutomationHistory> {
        unavailable()
    }
    fn save(&self, _: Uuid, _: SaveAutomationRule) -> AutomationFuture<AutomationRule> {
        unavailable()
    }
    fn set_enabled(&self, _: Uuid, _: String, _: i64, _: bool) -> AutomationFuture<AutomationRule> {
        unavailable()
    }
    fn set_archived(
        &self,
        _: Uuid,
        _: String,
        _: i64,
        _: bool,
    ) -> AutomationFuture<AutomationRule> {
        unavailable()
    }
}
impl BoardTransport for Unavailable {
    #[cfg(test)]
    fn extraction_availability(&self) -> BoardFuture<ExtractionAvailability> {
        if self.extraction.is_none() {
            return unavailable();
        }
        Box::pin(async {
            Ok(ExtractionAvailability {
                ai_configured: false,
                message: "AI extraction uses the configured OpenAI model. Set ExtractInfo:ApiKey and ExtractInfo:Model on the server; local extraction modes need no service.".into(),
            })
        })
    }

    #[cfg(test)]
    fn run_column_extraction(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: ExtractionRequest,
    ) -> ExtractionFuture<ExtractionResult> {
        let result = self
            .extraction
            .as_ref()
            .filter(|state| {
                (state.board, state.item, state.column) == (board, item, column)
                    && state.expected_save.expected_revision == input.expected_revision
                    && state.expected_save.expected_column_revision
                        == input.expected_column_revision
            })
            .and_then(|state| state.runs.borrow_mut().pop_front());
        Box::pin(async move { result.unwrap_or(Err(EditError::Transport.into())) })
    }

    #[cfg(test)]
    fn save_extracted_value(
        &self,
        board: Uuid,
        item: Uuid,
        column: Uuid,
        input: SaveExtractedValue,
    ) -> ExtractionFuture<TypedCell> {
        let saved = self
            .extraction
            .as_ref()
            .filter(|state| {
                (state.board, state.item, state.column) == (board, item, column)
                    && state.expected_save == input
            })
            .and_then(|state| state.saved.borrow_mut().take());
        Box::pin(async move { saved.ok_or(EditError::Transport.into()) })
    }

    #[cfg(test)]
    fn connection_items(
        &self,
        board: Uuid,
        column: Uuid,
        target: Uuid,
        _: String,
        offset: u32,
    ) -> BoardFuture<ConnectionItemPage> {
        let page = self
            .dependency
            .as_ref()
            .filter(|state| state.board == board && state.column == column && board == target)
            .and_then(|state| state.pages.iter().find(|page| page.offset == offset))
            .cloned();
        Box::pin(async move { page.ok_or(EditError::Transport) })
    }

    #[cfg(test)]
    fn connection_cell(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
    ) -> BoardFuture<ConnectionCell> {
        let baseline = self
            .dependency
            .as_ref()
            .filter(|state| (state.board, state.column, state.item) == (board, column, item))
            .and_then(|state| state.baselines.borrow_mut().pop_front());
        Box::pin(async move { baseline.ok_or(EditError::Transport) })
    }

    #[cfg(test)]
    fn save_connections(
        &self,
        board: Uuid,
        column: Uuid,
        item: Uuid,
        _: SaveBoardConnections,
    ) -> BoardFuture<ConnectionCell> {
        let result = self
            .dependency
            .as_ref()
            .filter(|state| (state.board, state.column, state.item) == (board, column, item))
            .map_or(Err(EditError::Transport), |state| state.save.clone());
        Box::pin(async move { result })
    }

    #[cfg(test)]
    fn time_tracking_history(
        &self,
        _: Uuid,
        _: Uuid,
        _: Uuid,
        offset: u32,
    ) -> BoardFuture<TrackedHistory> {
        let history = self
            .time_tracking
            .as_ref()
            .filter(|_| offset == 0)
            .map(|state| state.history.borrow().clone());
        Box::pin(async move { history.ok_or(EditError::Transport) })
    }

    #[cfg(test)]
    fn change_time_session(
        &self,
        _: Uuid,
        item: Uuid,
        column: Uuid,
        input: ChangeTimeSession,
    ) -> BoardFuture<TimeSessionOutcome> {
        let Some(state) = &self.time_tracking else {
            return unavailable();
        };
        let mut changes = state.changes.borrow_mut();
        let Some((expected, _, _)) = changes.front() else {
            return unavailable();
        };
        if expected.action != input.action
            || expected.expected_revision != input.expected_revision
            || expected.start != input.start
            || expected.end != input.end
            || input.session_id.is_nil()
            || (!expected.session_id.is_nil() && expected.session_id != input.session_id)
            || state
                .retry
                .get()
                .is_some_and(|(action, id)| action == input.action && id != input.session_id)
        {
            return unavailable();
        }
        let (_, mut outcome, mut history) =
            changes.pop_front().expect("checked Time tracking response");
        if let TimeSessionOutcome::Accepted(cell) = &mut outcome {
            if cell.item_id != item || cell.column_id != column {
                return unavailable();
            }
            if let CellValue::TimeTracking(value) = &mut cell.value
                && value.running_id == Some(Uuid::nil())
            {
                value.running_id = Some(input.session_id);
            }
            state.retry.set(None);
        } else {
            state.retry.set(Some((input.action, input.session_id)));
        }
        for session in &mut history.sessions {
            if session.id.is_nil() {
                session.id = input.session_id;
            }
        }
        state.history.replace(history);
        Box::pin(async move { Ok(outcome) })
    }

    #[cfg(test)]
    fn mirror_choices(&self, _: Uuid, _: Uuid) -> BoardFuture<Vec<MirrorBoardChoice>> {
        let choices = self.mirror.as_ref().map(|mirror| mirror.choices.clone());
        Box::pin(async move { choices.ok_or(EditError::Transport) })
    }

    #[cfg(test)]
    fn connection_preview(&self, board: Uuid, item: Uuid) -> BoardFuture<ConnectionPreview> {
        let preview = self
            .mirror
            .as_ref()
            .map(|mirror| &mirror.preview)
            .filter(|preview| preview.board_id == board && preview.item_id == item)
            .cloned();
        Box::pin(async move { preview.ok_or(EditError::Transport) })
    }

    #[cfg(test)]
    fn run_button(&self, _: Uuid, _: Uuid, _: Uuid, click_id: Uuid) -> BoardFuture<ButtonOutcome> {
        let Some(buttons) = self.buttons.clone() else {
            return unavailable();
        };
        Box::pin(async move {
            buttons.click_ids.borrow_mut().push(click_id);
            buttons
                .results
                .borrow_mut()
                .pop_front()
                .unwrap_or(Err(EditError::Transport))
        })
    }
    fn save_cell(
        &self,
        _board: Uuid,
        _column: Uuid,
        _item: Uuid,
        _edit: CellEdit,
    ) -> BoardFuture<TypedCell> {
        #[cfg(test)]
        if let Some(saved) = &self.saved_window_cell
            && saved.column_id == _column
            && saved.item_id == _item
            && _edit
                .revision
                .checked_add(if self.projected_text_removal.is_some() {
                    2
                } else {
                    1
                })
                == Some(saved.revision)
            && saved.value == _edit.value
        {
            let saved = saved.clone();
            return Box::pin(async move { Ok(saved) });
        }
        #[cfg(test)]
        if let Some(test) = &self.windowed_status {
            let CellValue::Status(value) = &_edit.value else {
                return unavailable();
            };
            assert!(
                test.steps[0]
                    .2
                    .status
                    .as_ref()
                    .is_none_or(|status| status.column_id != _column)
            );
            let result = test.write(
                _column,
                _item,
                &StatusEdit {
                    revision: _edit.revision,
                    value: value.clone(),
                    operation_id: None,
                },
            );
            return Box::pin(async move {
                result.map(|accepted| TypedCell {
                    column_id: _column,
                    item_id: accepted.item_id,
                    revision: accepted.revision,
                    value: CellValue::Status(accepted.value),
                })
            });
        }
        #[cfg(test)]
        if let Some(mirror) = &self.mirror
            && mirror.preview.board_id == _board
            && mirror.saved.column_id == _column
            && mirror.saved.item_id == _item
            && mirror.saved.value == _edit.value
            && _edit.revision.checked_add(1) == Some(mirror.saved.revision)
        {
            let saved = mirror.saved.clone();
            return Box::pin(async move { Ok(saved) });
        }
        if let Some(writes) = &self.writes {
            writes.set(writes.get() + 1);
        }
        unavailable()
    }
    fn read_columns(&self, _: Uuid) -> BoardFuture<ColumnTable> {
        #[cfg(test)]
        if let Some(formula) = self
            .formula_column
            .as_ref()
            .filter(|formula| formula.saved.get())
        {
            let accepted = formula.accepted.clone();
            return Box::pin(async move { Ok(accepted) });
        }
        let columns = self.columns.clone();
        Box::pin(async move { columns.ok_or(EditError::Transport) })
    }
    fn create_column(&self, _board: Uuid, _input: CreateColumn) -> ColumnSaveFuture {
        #[cfg(test)]
        if let Some(extraction) = &self.extraction {
            let result = if _board == extraction.board
                && _input.id == extraction.column
                && _input.kind == ColumnKind::ExtractInfo
                && _input.extraction.as_ref() == Some(&extraction.expected)
            {
                Ok(extraction.columns.clone())
            } else {
                Err(EditError::InvalidDraft.into())
            };
            return Box::pin(async move { result });
        }
        #[cfg(test)]
        if let Some(dependency) = &self.dependency {
            let error = if _board == dependency.board
                && _input.kind == ColumnKind::Dependency
                && _input.connection_config.is_none()
                && !_input.preserve_text_on_connect
            {
                EditError::DependencyExists
            } else {
                EditError::InvalidDraft
            };
            return Box::pin(async move { Err(error.into()) });
        }
        #[cfg(test)]
        if let Some(formula) = &self.formula_column {
            if _input.formula.as_ref() == Some(&formula.expected) {
                formula.saved.set(true);
                let accepted = formula.accepted.clone();
                return Box::pin(async move { Ok(accepted) });
            }
            return Box::pin(async {
                Err(ColumnSaveError::FormulaInvalid(
                    "Test Formula syntax error.".into(),
                ))
            });
        }
        Box::pin(async { Err(EditError::Transport.into()) })
    }
    fn table(&self, _: Uuid) -> BoardFuture<MainTableRead> {
        let table = self.table.clone();
        #[cfg(test)]
        let table = table.filter(|_| {
            self.group_lifecycle.is_none()
                && self.fold.is_none()
                && !self.group_order
                && self.windowed_command.is_none()
                && self.windowed_status.is_none()
                && self.saved_view_projection.is_none()
                && self.projected_text_removal.is_none()
                && (self.root_audit.is_none() || self.item_window.is_none())
        });
        Box::pin(async move { table.ok_or(EditError::Transport) })
    }
    #[cfg(test)]
    fn table_structure(&self, board: Uuid, search: &str) -> BoardFuture<MainTableRead> {
        if self.expected_search.as_deref().unwrap_or_default() != search {
            return unavailable();
        }
        if self.expected_search.is_some()
            || self.saved_view_projection.is_some()
            || self.group_lifecycle.is_some()
            || self.fold.is_some()
            || self.group_order
            || self.windowed_command.is_some()
            || self.windowed_status.is_some()
            || (self.root_audit.is_some() && self.item_window.is_some())
        {
            let table = self.table.clone();
            return Box::pin(async move { table.ok_or(EditError::Transport) });
        }
        self.table(board)
    }
    #[cfg(test)]
    fn table_structure_with_filters(
        &self,
        board: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<MainTableRead> {
        if let Some((expected, _, _)) = &self.projected_text_removal {
            return if expected == filters {
                self.table_structure(board, search)
            } else {
                unavailable()
            };
        }
        if self.matches_saved_view(search, filters) {
            if let Some((layout, _)) = &self.saved_view_projection {
                let layout = layout.clone();
                return Box::pin(async move { Ok(layout) });
            }
            return self.table(board);
        }
        if *filters == ViewFilters::default() {
            self.table_structure(board, search)
        } else {
            unavailable()
        }
    }
    #[cfg(test)]
    fn column_structure(&self, _: Uuid) -> BoardFuture<Option<ColumnTable>> {
        let columns = self.columns.clone().or_else(|| {
            let table = self.table.as_ref().filter(|table| {
                !table.is_structure()
                    && !table.is_name_only()
                    && table
                        .groups()
                        .iter()
                        .all(|group| group.items().len() == group.item_count())
            })?;
            Some(ColumnTable {
                actor_id: self
                    .views
                    .iter()
                    .flatten()
                    .map(|view| view.owner)
                    .find(|actor| !actor.is_nil())
                    .unwrap_or_else(|| Uuid::from_u128(1)),
                user_presentation: Default::default(),
                board_revision: table.revision(),
                can_manage: table.is_manageable(),
                columns: Vec::new(),
                hidden_columns: Vec::new(),
                cells: Vec::new(),
            })
        });
        Box::pin(async move { Ok(columns) })
    }
    #[cfg(test)]
    fn table_window(
        &self,
        _: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
    ) -> BoardFuture<TableWindow> {
        if self.expected_search.as_deref().unwrap_or_default() != search {
            return unavailable();
        }
        // The label fixture only supplies the page from after the rename.
        if self.status_label_revisions.get().is_some() {
            return unavailable();
        }
        let window = self
            .windowed_status
            .as_ref()
            .and_then(|test| {
                if test.bulk_windows.is_empty() || (test.exact_row.is_some() && limit == 1) {
                    return Some(test.current().2.clone());
                }
                test.bulk_windows
                    .iter()
                    .find(|window| {
                        (test.exact_row.is_some() || test.completed.get() == test.steps.len())
                            && window.offset == offset
                            && window.items.len() == limit
                    })
                    .cloned()
            })
            .or_else(|| {
                self.later_window
                    .clone()
                    .filter(|page| page.offset == offset)
            })
            .or_else(|| self.item_window.clone());
        let text_removal = self.projected_text_removal.is_some();
        Box::pin(async move {
            window
                .filter(|window| {
                    window.offset == offset
                        && (window.items.len() == limit
                            || (text_removal && limit == 1 && window.items.is_empty()))
                })
                .ok_or(EditError::Transport)
        })
    }
    #[cfg(test)]
    fn table_window_with_filters(
        &self,
        board: Uuid,
        offset: usize,
        limit: usize,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        if let Some((expected, _, _)) = &self.projected_text_removal {
            return if expected == filters {
                self.table_window(board, offset, limit, search)
            } else {
                unavailable()
            };
        }
        if let Some((_, windows)) = &self.saved_view_projection
            && self.matches_saved_view(search, filters)
        {
            let window = windows
                .iter()
                .find(|window| window.offset == offset && window.items.len() == limit)
                .cloned();
            return Box::pin(async move { window.ok_or(EditError::Transport) });
        }
        if *filters == ViewFilters::default() {
            self.table_window(board, offset, limit, search)
        } else {
            unavailable()
        }
    }
    #[cfg(test)]
    fn projected_table_item(
        &self,
        _: Uuid,
        item: Uuid,
        search: &str,
        filters: &ViewFilters,
    ) -> BoardFuture<TableWindow> {
        let proof = self
            .projected_text_removal
            .as_ref()
            .filter(|(expected, target, _)| expected == filters && target.id == item)
            .filter(|_| self.expected_search.as_deref() == Some(search))
            .map(|(_, _, window)| window.clone())
            .or_else(|| {
                self.windowed_status
                    .as_ref()
                    .filter(|_| search.is_empty() && *filters == ViewFilters::default())
                    .and_then(|test| {
                        if let Some(window) = &test.exact_row {
                            return window
                                .items
                                .iter()
                                .any(|row| row.id == item)
                                .then(|| window.clone());
                        }
                        if test.bulk_windows.is_empty() {
                            return None;
                        }
                        test.steps
                            .iter()
                            .take(test.completed.get())
                            .find(|(expected, _, _)| expected.1 == item)
                            .map(|(_, _, window)| window.clone())
                    })
            });
        Box::pin(async move { proof.ok_or(EditError::Transport) })
    }
    #[cfg(test)]
    fn table_item(&self, _: Uuid, item: Uuid) -> BoardFuture<SavedItem> {
        let row =
            self.projected_text_removal
                .iter()
                .map(|(_, target, _)| target)
                .chain(&self.selected_rows)
                .find(|row| row.id == item)
                .cloned()
                .or_else(|| {
                    self.windowed_status
                        .as_ref()
                        .filter(|test| !test.bulk_windows.is_empty())
                        .and_then(|test| {
                            test.steps.iter().take(test.completed.get()).find_map(
                                |(_, _, window)| {
                                    window.items.first().filter(|row| row.id == item).cloned()
                                },
                            )
                        })
                });
        Box::pin(async move { row.ok_or(EditError::Missing) })
    }
    #[cfg(test)]
    fn group_selection(&self, _: Uuid, group: &str, search: &str) -> BoardFuture<GroupSelection> {
        let result = self
            .windowed_status
            .as_ref()
            .and_then(|test| test.bulk_groups.iter().find(|read| read.group_id == group))
            .cloned()
            .map(Ok)
            .or_else(|| self.group_selection.clone())
            .unwrap_or(Err(EditError::Transport))
            .and_then(|selection| selection.checked(group, search));
        Box::pin(async move { result })
    }
    #[cfg(test)]
    fn range_selection(
        &self,
        _: Uuid,
        anchor: Uuid,
        target: Uuid,
        search: &str,
    ) -> BoardFuture<RangeSelection> {
        let result = self
            .range_selection
            .clone()
            .unwrap_or(Err(EditError::Transport))
            .and_then(|selection| selection.checked(anchor, target, search));
        Box::pin(async move { result })
    }
    fn command(&self, _: Uuid, _command: TableCommand) -> BoardFuture<()> {
        #[cfg(test)]
        if let Some((expected, result)) = &self.windowed_command {
            let mut expected = expected.clone();
            if let (
                TableCommand::Selection { operation, .. },
                TableCommand::Selection {
                    operation: actual, ..
                },
            ) = (&mut expected, &_command)
                && operation.is_nil()
            {
                *operation = *actual;
            }
            if expected.method() == _command.method()
                && expected.path() == _command.path()
                && expected.body() == _command.body()
            {
                let result = *result;
                return Box::pin(async move { result });
            }
        }
        #[cfg(test)]
        if self.group_order
            && let TableCommand::GroupOrder {
                board_revision,
                ids,
            } = &_command
            && self.table.as_ref().is_some_and(|table| {
                board_revision.checked_add(1) == Some(table.revision())
                    && ids
                        .iter()
                        .map(String::as_str)
                        .eq(table.groups().iter().map(|group| group.id()))
            })
        {
            return Box::pin(async { Ok(()) });
        }
        #[cfg(test)]
        if let Some((groups, fold)) = &self.fold
            && let TableCommand::Fold {
                view_revision,
                ids,
                collapsed,
            } = &_command
            && ids == groups
            && collapsed == fold
            && view_revision.checked_add(1) == self.table.as_ref().map(MainTableRead::view_revision)
        {
            return Box::pin(async { Ok(()) });
        }
        #[cfg(test)]
        if let Some((group, restoring)) = &self.group_lifecycle
            && let TableCommand::Group {
                id,
                restore,
                board_revision,
                ..
            } = &_command
            && id == group
            && restore == restoring
            && board_revision.checked_add(1) == self.table.as_ref().map(MainTableRead::revision)
        {
            return Box::pin(async { Ok(()) });
        }
        #[cfg(test)]
        if let Some(root) = &self.root_audit
            && let TableCommand::Root {
                id,
                revision,
                board_revision,
                action,
                ..
            } = &_command
            && *id == root.item
            && Some(*board_revision) == self.table.as_ref().map(|table| table.revision() - 1)
            && match action {
                boardcraft_client::RootAction::Archive => root.archiving && *revision == 1,
                boardcraft_client::RootAction::Restore => !root.archiving && *revision == 2,
                _ => false,
            }
        {
            if !root.archiving {
                root.restored.set(true);
            }
            return Box::pin(async { Ok(()) });
        }
        #[cfg(test)]
        if let Some((item, target)) = &self.same_board_move {
            use boardcraft_client::SelectionAction;

            let confirmed = match _command {
                TableCommand::Selection {
                    items,
                    action: SelectionAction::Move(group),
                    ..
                } => items == [(*item, 1)] && group == *target,
                _ => false,
            };
            if confirmed {
                return Box::pin(async { Ok(()) });
            }
        }
        unavailable()
    }
    fn recovery(&self, _: Uuid, _: RecoveryRequest) -> BoardFuture<ArchiveRead> {
        #[cfg(test)]
        if let Some(root) = &self.root_audit {
            let response = match (&root.after_restore, root.restored.get()) {
                (Some(restored), true) => Some(restored.clone()),
                (Some(_), false) => root.recovery.borrow().clone(),
                (None, _) => root.recovery.borrow_mut().take(),
            };
            return Box::pin(async move { response.ok_or(EditError::Transport) });
        }
        unavailable()
    }
    fn name_for_retry(&self, _: Uuid, _: Uuid) -> BoardFuture<SavedItem> {
        unavailable()
    }
    fn rename(&self, _: Uuid, _item: Uuid, _edit: NameEdit) -> BoardFuture<SavedItem> {
        #[cfg(test)]
        if let Some(saved) = self
            .item_window
            .as_ref()
            .and_then(|window| window.items.first())
            && saved.id == _item
            && saved.title == _edit.title.trim()
            && _edit.revision.checked_add(1) == Some(saved.revision)
        {
            let saved = saved.clone();
            return Box::pin(async move { Ok(saved) });
        }
        unavailable()
    }
    fn read_status(&self, _: Uuid) -> BoardFuture<StatusTable> {
        unavailable()
    }
    fn set_status(
        &self,
        _: Uuid,
        _column: Uuid,
        _item: Uuid,
        _edit: StatusEdit,
    ) -> BoardFuture<StatusCell> {
        #[cfg(test)]
        if let Some(test) = &self.windowed_status {
            assert!(
                _edit.operation_id.is_some()
                    || test.steps[0]
                        .2
                        .status
                        .as_ref()
                        .is_none_or(|status| status.column_id == _column)
            );
            let result = test.write(_column, _item, &_edit);
            return Box::pin(async move { result });
        }
        unavailable()
    }
    fn read_status_labels(&self, _: Uuid, _column: Uuid) -> BoardFuture<StatusLabels> {
        #[cfg(test)]
        if let Some(labels) = self
            .status_labels
            .borrow()
            .iter()
            .find(|labels| labels.column_id == _column)
            .cloned()
        {
            return Box::pin(async move { Ok(labels) });
        }
        unavailable()
    }
    fn save_status_label(
        &self,
        _: Uuid,
        _column: Uuid,
        _key: String,
        _edit: StatusLabelEdit,
    ) -> BoardFuture<SavedStatusLabel> {
        #[cfg(test)]
        if let Some(choice) = self
            .status_labels
            .borrow_mut()
            .iter_mut()
            .find(|labels| labels.column_id == _column && labels.can_edit)
            .and_then(|labels| labels.choices.iter_mut().find(|choice| choice.key == _key))
        {
            if let Some(label) = _edit.label {
                choice.label = label;
            }
            if let Some(color) = _edit.color {
                choice.color = color;
            }
            let saved = SavedStatusLabel {
                choice: choice.clone(),
                revisions: self.status_label_revisions.take(),
            };
            return Box::pin(async move { Ok(saved) });
        }
        unavailable()
    }
    #[cfg(test)]
    fn read_view_catalog(&self, board: Uuid) -> BoardFuture<ViewCatalog> {
        let result = self.fixture_catalog(board);
        Box::pin(async move { result })
    }
    #[cfg(test)]
    fn select_board_view(&self, board: Uuid, view: Uuid) -> BoardFuture<ViewCatalog> {
        let result = self.fixture_catalog(board).and_then(|catalog| {
            if !catalog.views.iter().any(|entry| entry.id == view) {
                return Err(EditError::Missing);
            }
            let revision = if self.view_selection.get().1 == 0 {
                2
            } else {
                self.view_selection.get().1 + 1
            };
            self.view_selection.set((Some(view), revision));
            self.fixture_catalog(board)
        });
        Box::pin(async move { result })
    }
    #[cfg(test)]
    fn read_table_structure(
        &self,
        board: Uuid,
        query: TableViewQuery,
    ) -> BoardFuture<MainTableRead> {
        let saved = match self.fixture_view(board, &query) {
            Ok(saved) => saved,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let search = query
            .settings
            .as_ref()
            .or(saved.settings.as_ref())
            .map_or(saved.filter.trim(), |settings| settings.search.trim())
            .to_owned();
        let read = self.table_structure_with_filters(board, &search, &saved.filters);
        Box::pin(async move { Ok(Self::fixture_structure(read.await?, saved, &query)) })
    }
    #[cfg(test)]
    fn read_table_window(
        &self,
        board: Uuid,
        query: TableViewQuery,
        offset: usize,
        limit: usize,
    ) -> BoardFuture<TableWindow> {
        let saved = match self.fixture_view(board, &query) {
            Ok(saved) => saved,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let search = query
            .settings
            .as_ref()
            .or(saved.settings.as_ref())
            .map_or(saved.filter.trim(), |settings| settings.search.trim())
            .to_owned();
        let read = self.read_table_structure(board, query.clone());
        if self.item_window.is_none()
            && self.saved_view_projection.is_none()
            && self.windowed_status.is_none()
            && self.table.as_ref().is_some_and(|table| {
                !table.is_structure()
                    && !table.is_name_only()
                    && table
                        .groups()
                        .iter()
                        .all(|group| group.items().len() == group.item_count())
            })
        {
            let columns = self.column_structure(board);
            let items = self
                .table
                .as_ref()
                .unwrap()
                .groups()
                .iter()
                .flat_map(|group| {
                    group.items().iter().cloned().map(move |mut item| {
                        item.group_id = Some(group.id().to_owned());
                        item
                    })
                })
                .skip(offset)
                .take(limit)
                .collect::<Vec<_>>();
            return Box::pin(async move {
                let read = read.await?;
                let mut columns = columns.await?.ok_or(EditError::Transport)?;
                columns
                    .cells
                    .retain(|cell| items.iter().any(|item| item.id == cell.item_id));
                TableWindow {
                    offset,
                    board_revision: read.revision(),
                    view_revision: read.view_revision(),
                    search_revision: read.search_revision(),
                    items,
                    columns,
                    status: None,
                }
                .checked_view(offset, limit)
            });
        }
        let window = self.table_window_with_filters(board, offset, limit, &search, &saved.filters);
        Box::pin(async move { Ok(Self::fixture_window(&read.await?, window.await?)) })
    }
    #[cfg(test)]
    fn read_projected_table_item(
        &self,
        board: Uuid,
        query: TableViewQuery,
        item: Uuid,
    ) -> BoardFuture<TableWindow> {
        let saved = match self.fixture_view(board, &query) {
            Ok(saved) => saved,
            Err(error) => return Box::pin(async move { Err(error) }),
        };
        let search = query
            .settings
            .as_ref()
            .or(saved.settings.as_ref())
            .map_or(saved.filter.trim(), |settings| settings.search.trim())
            .to_owned();
        let read = self.read_table_structure(board, query);
        let window = self.projected_table_item(board, item, &search, &saved.filters);
        Box::pin(async move { Ok(Self::fixture_window(&read.await?, window.await?)) })
    }
    #[cfg(test)]
    fn read_table_group_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        group: String,
    ) -> BoardFuture<GroupSelection> {
        let read = self.read_table_structure(board, query);
        let selection = self.group_selection(board, &group, "");
        Box::pin(async move {
            let read = read.await?;
            let mut selected = selection.await?;
            selected.view_revision = read.view_revision();
            selected.search_revision = read.search_revision();
            for item in &mut selected.items {
                if item.group_id.is_none() {
                    item.group_id = Some(group.clone());
                }
            }
            Ok(selected)
        })
    }
    #[cfg(test)]
    fn read_table_range_selection(
        &self,
        board: Uuid,
        query: TableViewQuery,
        anchor: Uuid,
        target: Uuid,
    ) -> BoardFuture<RangeSelection> {
        let read = self.read_table_structure(board, query);
        let selection = self.range_selection(board, anchor, target, "");
        Box::pin(async move {
            let read = read.await?;
            let mut selected = selection.await?;
            selected.view_revision = read.view_revision();
            selected.search_revision = read.search_revision();
            for item in &mut selected.items {
                if item.group_id.is_none() {
                    item.group_id = selected
                        .groups
                        .iter()
                        .find(|group| group.item_ids.contains(&item.id))
                        .map(|group| group.group_id.clone());
                }
            }
            Ok(selected)
        })
    }
    fn map_report(&self, board: Uuid, view: Uuid, _: MapQuery) -> BoardFuture<MapReport> {
        let report = self
            .map_report
            .clone()
            .filter(|report| report.board_id == board && report.view_id == view);
        Box::pin(async move { report.ok_or(EditError::Transport) })
    }
    fn read_label_draft(&self, _key: String) -> BoardFuture<Option<String>> {
        #[cfg(test)]
        if let Some(extraction) = self
            .extraction
            .as_ref()
            .filter(|_| _key.starts_with("extraction:"))
        {
            let value = extraction.drafts.borrow().get(&_key).cloned();
            return Box::pin(async move { Ok(value) });
        }
        #[cfg(test)]
        if _key.starts_with("bulk-status:")
            || _key.starts_with("map-view:")
            || _key.starts_with("kanban-view:")
            || _key.starts_with("calendar-view:")
            || _key.starts_with("timeline-view:")
            || _key.starts_with("gantt-view:")
            || _key.starts_with("charts-view:")
            || _key.starts_with("chart-widgets:")
            || _key.starts_with("table-view:")
            || _key.starts_with("form-draft:")
            || _key.starts_with("form-response:")
            || _key.starts_with("item-entry:")
        {
            let value = self.drafts.borrow().get(&_key).cloned();
            return Box::pin(async move { Ok(value) });
        }
        Box::pin(async { Ok(None) })
    }
    fn update_label_draft(
        &self,
        _key: String,
        _expected: Option<String>,
        _wanted: Option<String>,
    ) -> BoardFuture<bool> {
        #[cfg(test)]
        if let Some(extraction) = self
            .extraction
            .as_ref()
            .filter(|_| _key.starts_with("extraction:"))
        {
            let mut drafts = extraction.drafts.borrow_mut();
            if drafts.get(&_key) != _expected.as_ref() {
                return Box::pin(async { Ok(false) });
            }
            if let Some(value) = _wanted {
                drafts.insert(_key, value);
            } else {
                drafts.remove(&_key);
            }
            return Box::pin(async { Ok(true) });
        }
        #[cfg(test)]
        if _key.starts_with("bulk-status:")
            || _key.starts_with("map-view:")
            || _key.starts_with("kanban-view:")
            || _key.starts_with("calendar-view:")
            || _key.starts_with("timeline-view:")
            || _key.starts_with("gantt-view:")
            || _key.starts_with("charts-view:")
            || _key.starts_with("chart-widgets:")
            || _key.starts_with("table-view:")
            || _key.starts_with("form-draft:")
            || _key.starts_with("form-response:")
            || _key.starts_with("item-entry:")
        {
            let mut drafts = self.drafts.borrow_mut();
            if drafts.get(&_key) != _expected.as_ref() {
                return Box::pin(async { Ok(false) });
            }
            if let Some(value) = _wanted {
                drafts.insert(_key, value);
            } else {
                drafts.remove(&_key);
            }
        }
        Box::pin(async { Ok(true) })
    }
}
impl Session {
    pub(crate) fn unavailable() -> Self {
        Self::new(Rc::new(Unavailable::default()))
    }

    #[cfg(test)]
    pub(crate) fn with_status_labels_for_tests(
        labels: Vec<StatusLabels>,
        revisions: StatusLabelRevisions,
        next_window: TableWindow,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            status_labels: RefCell::new(labels),
            status_label_revisions: Cell::new(Some(revisions)),
            item_window: Some(next_window),
            ..Default::default()
        }))
    }

    pub(crate) fn with_snapshot_for_tests(table: MainTableRead) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            ..Default::default()
        }))
    }
    pub(crate) fn with_snapshot_and_views_for_tests(
        table: MainTableRead,
        views: Vec<SavedView>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            views: Some(views),
            ..Default::default()
        }))
    }
    pub(crate) fn with_map_snapshot_for_tests(
        table: MainTableRead,
        view: SavedView,
        report: MapReport,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            views: Some(vec![view]),
            map_report: Some(report),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_saved_view_windows_for_tests(
        table: MainTableRead,
        first: TableWindow,
        saved: SavedView,
        projected: MainTableRead,
        windows: Vec<TableWindow>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(first.columns.clone()),
            item_window: Some(first),
            views: Some(vec![saved]),
            saved_view_projection: Some((projected, windows)),
            ..Default::default()
        }))
    }
    pub(crate) fn with_column_snapshot_for_tests(
        table: MainTableRead,
        columns: ColumnTable,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            ..Default::default()
        }))
    }
    pub(crate) fn with_column_snapshot_and_writes_for_tests(
        table: MainTableRead,
        columns: ColumnTable,
        writes: Rc<std::cell::Cell<usize>>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            writes: Some(writes),
            ..Default::default()
        }))
    }
    #[cfg(test)]
    pub(crate) fn with_column_snapshot_and_buttons_for_tests(
        table: MainTableRead,
        columns: ColumnTable,
        buttons: Rc<ButtonTestState>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            buttons: Some(buttons),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_item_audit_window_for_tests(window: TableWindow) -> Self {
        Self::new(Rc::new(Unavailable {
            item_window: Some(window),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_group_selection_for_tests(
        selection: Result<GroupSelection, EditError>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            group_selection: Some(selection),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_range_selection_for_tests(
        selection: Result<RangeSelection, EditError>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            range_selection: Some(selection),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_search_window_for_tests(
        expected_search: &str,
        table: MainTableRead,
        columns: ColumnTable,
        window: TableWindow,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            item_window: Some(window),
            expected_search: Some(expected_search.into()),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_search_window_and_cell_save_for_tests(
        expected_search: &str,
        table: MainTableRead,
        window: TableWindow,
        later: TableWindow,
        saved: TypedCell,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            later_window: Some(later),
            table: Some(table),
            columns: Some(ColumnTable {
                cells: Vec::new(),
                ..window.columns.clone()
            }),
            item_window: Some(window),
            saved_window_cell: Some(saved),
            expected_search: Some(expected_search.into()),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_projected_text_removal_for_tests(
        search: &str,
        filters: ViewFilters,
        table: MainTableRead,
        window: TableWindow,
        proof: TableWindow,
        target: SavedItem,
        saved: TypedCell,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            columns: Some(ColumnTable {
                cells: Vec::new(),
                ..window.columns.clone()
            }),
            table: Some(table),
            item_window: Some(window),
            saved_window_cell: Some(saved),
            projected_text_removal: Some((filters, target, proof)),
            expected_search: Some(search.into()),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_group_fold_for_tests(
        table: MainTableRead,
        window: TableWindow,
        groups: &[&str],
        collapsed: bool,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(window.columns.clone()),
            item_window: Some(window),
            fold: Some((
                groups.iter().map(|id| (*id).to_owned()).collect(),
                collapsed,
            )),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_group_order_for_tests(table: MainTableRead, window: TableWindow) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(window.columns.clone()),
            item_window: Some(window),
            group_order: true,
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_windowed_command_for_tests(
        table: MainTableRead,
        window: TableWindow,
        selected_rows: Vec<SavedItem>,
        expected: TableCommand,
        result: Result<(), EditError>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(window.columns.clone()),
            item_window: Some(window),
            selected_rows,
            windowed_command: Some((expected, result)),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_windowed_status_for_tests(
        table: MainTableRead,
        window: TableWindow,
        exact_row: Option<TableWindow>,
        expected: (Uuid, Uuid, StatusEdit),
        result: Result<StatusCell, EditError>,
        writes: Rc<Cell<usize>>,
    ) -> Self {
        Self::with_windowed_status_steps_for_tests(
            table,
            vec![(expected, result, window)],
            exact_row,
            writes,
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn with_windowed_status_steps_for_tests(
        table: MainTableRead,
        steps: Vec<WindowedStatusStep>,
        exact_row: Option<TableWindow>,
        writes: Rc<Cell<usize>>,
        last_operation: Option<Rc<Cell<Option<Uuid>>>>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(steps[0].2.columns.clone()),
            windowed_status: Some(WindowedStatusTest {
                writes,
                last_operation,
                completed: Cell::new(0),
                steps,
                exact_row,
                bulk_windows: Vec::new(),
                bulk_groups: Vec::new(),
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_group_bulk_status_for_tests(
        table: MainTableRead,
        steps: Vec<WindowedStatusStep>,
        groups: Vec<GroupSelection>,
        windows: Vec<TableWindow>,
        writes: Rc<Cell<usize>>,
        search: &str,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(ColumnTable {
                cells: Vec::new(),
                ..windows[0].columns.clone()
            }),
            expected_search: (!search.is_empty()).then(|| search.into()),
            windowed_status: Some(WindowedStatusTest {
                writes,
                last_operation: None,
                completed: Cell::new(0),
                steps,
                exact_row: None,
                bulk_windows: windows,
                bulk_groups: groups,
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_reconnected_status_for_tests(
        table: MainTableRead,
        exact_row: TableWindow,
        cached_window: TableWindow,
        groups: Vec<GroupSelection>,
        next_write: WindowedStatusStep,
        writes: Rc<Cell<usize>>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(ColumnTable {
                cells: Vec::new(),
                ..cached_window.columns.clone()
            }),
            windowed_status: Some(WindowedStatusTest {
                writes,
                last_operation: None,
                completed: Cell::new(0),
                steps: vec![next_write],
                exact_row: Some(exact_row),
                bulk_windows: vec![cached_window],
                bulk_groups: groups,
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_group_lifecycle_snapshot_for_tests(
        table: MainTableRead,
        window: TableWindow,
        group: &str,
        restore: bool,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(window.columns.clone()),
            item_window: Some(window),
            group_lifecycle: Some((group.into(), restore)),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_same_board_move_for_tests(
        table: MainTableRead,
        columns: ColumnTable,
        item: Uuid,
        target: &str,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            same_board_move: Some((item, target.into())),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_root_audit_for_tests(
        table: MainTableRead,
        columns: ColumnTable,
        item: Uuid,
        archiving: bool,
        recovery: ArchiveRead,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            root_audit: Some(RootAuditState {
                item,
                archiving,
                recovery: RefCell::new(Some(recovery)),
                after_restore: None,
                restored: Cell::new(false),
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_recovery_restore_for_tests(
        table: MainTableRead,
        columns: ColumnTable,
        item: Uuid,
        inventory: ArchiveRead,
        restored_inventory: ArchiveRead,
        window: Option<TableWindow>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            table: Some(table),
            columns: Some(columns),
            item_window: window,
            root_audit: Some(RootAuditState {
                item,
                archiving: false,
                recovery: RefCell::new(Some(inventory)),
                after_restore: Some(restored_inventory),
                restored: Cell::new(false),
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_formula_column_for_tests(
        read: ColumnTable,
        accepted: ColumnTable,
        expected: FormulaSettings,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            columns: Some(read),
            formula_column: Some(FormulaColumnTestState {
                accepted,
                expected,
                saved: Cell::new(false),
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_mirror_for_tests(
        choices: Vec<MirrorBoardChoice>,
        preview: ConnectionPreview,
        saved: TypedCell,
        window: TableWindow,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            item_window: Some(window),
            mirror: Some(MirrorTestState {
                choices,
                preview,
                saved,
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_time_tracking_for_tests(
        initial_history: TrackedHistory,
        changes: Vec<(ChangeTimeSession, TimeSessionOutcome, TrackedHistory)>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            time_tracking: Some(TimeTrackingTestState {
                history: RefCell::new(initial_history),
                changes: RefCell::new(changes.into()),
                retry: Cell::new(None),
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_dependency_for_tests(
        board: Uuid,
        column: Uuid,
        item: Uuid,
        pages: Vec<ConnectionItemPage>,
        baselines: Vec<ConnectionCell>,
        save: Result<ConnectionCell, EditError>,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            dependency: Some(DependencyTestState {
                board,
                column,
                item,
                pages,
                baselines: RefCell::new(baselines.into()),
                save,
            }),
            ..Default::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn with_extraction_for_tests(
        board: Uuid,
        expected: ExtractionSettings,
        columns: ColumnTable,
        runs: Vec<Result<ExtractionResult, ExtractionError>>,
        expected_save: SaveExtractedValue,
        saved: TypedCell,
    ) -> Self {
        Self::new(Rc::new(Unavailable {
            columns: Some(columns.clone()),
            extraction: Some(ExtractionTestState {
                board,
                item: saved.item_id,
                column: saved.column_id,
                expected,
                columns,
                runs: RefCell::new(runs.into()),
                expected_save,
                saved: RefCell::new(Some(saved)),
                drafts: RefCell::new(HashMap::new()),
            }),
            ..Default::default()
        }))
    }
}
