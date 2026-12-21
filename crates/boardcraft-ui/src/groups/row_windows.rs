use super::*;
use boardcraft_client::{
    ColumnKind, ColumnTable, GroupSelection, SavedItem, StatusCell, StatusLabelRevisions,
    StatusTable, TableWindow,
};
use futures::stream::{StreamExt, TryStreamExt};
use std::collections::HashSet;
use std::ops::Range;

const WINDOW_ROWS: usize = 48;
const PREFETCH_ROWS: usize = 48;
const MAX_ROW_REQUESTS: usize = 2;
// Two additional host read slots are available only when a jump leaves
// previous reads behind. Speculation must never occupy these slots.
const MAX_JUMP_REQUESTS: usize = 4;

pub(super) async fn table_view_snapshot(
    binding: &session::Session,
    board: Uuid,
    query: &boardcraft_client::TableViewQuery,
    pages: Vec<usize>,
) -> Result<(MainTableRead, ColumnTable, Vec<TableWindow>), EditError> {
    let (read, columns) = session::read_table_structure(binding, board, query).await?;
    let columns = columns.ok_or(EditError::PermissionDenied)?;
    // A filter, sort or grouping change can move rows. Stage the viewport
    // before replacing the layout so a deep scroll never paints an empty page.
    let count = read
        .view_groups()
        .iter()
        .map(|g| g.total_count + g.subitem_count)
        .sum::<usize>();
    let windows = futures::stream::iter(pages.into_iter().filter(|&page| page < count))
        .map(|page| async move {
            let limit = WINDOW_ROWS.min(count - page);
            let window = session::read_table_window(binding, board, query, page, limit).await?;
            if window.offset != page || window.items.len() != limit {
                return Err(EditError::Conflict);
            }
            Ok(window)
        })
        .buffered(MAX_ROW_REQUESTS)
        .try_collect::<Vec<_>>()
        .await?;
    if windows
        .iter()
        .any(|window| !same_snapshot(&read, &columns, window))
    {
        return Err(EditError::Conflict);
    }
    Ok((read, columns, windows))
}

pub(super) async fn first_table_view_window(
    binding: &session::Session,
    board: Uuid,
    query: &boardcraft_client::TableViewQuery,
    read: &MainTableRead,
    columns: &ColumnTable,
) -> Result<Option<TableWindow>, EditError> {
    let count = read
        .view_groups()
        .iter()
        .map(|group| group.total_count + group.subitem_count)
        .sum::<usize>();
    let limit = WINDOW_ROWS.min(count);
    let first = if limit == 0 {
        None
    } else {
        let first = session::read_table_window(binding, board, query, 0, limit).await?;
        if first.offset != 0 || first.items.len() != limit || !same_snapshot(read, columns, &first)
        {
            return Err(EditError::Conflict);
        }
        Some(first)
    };
    Ok(first)
}

pub(crate) type InitialRows = Task<Result<TableWindow, EditError>>;

pub(super) struct ReorderedRows {
    group: String,
    offset: usize,
    slots: Vec<Option<Uuid>>,
    affected: Range<usize>,
}

pub(super) struct BulkStatusProjectionQuery {
    query: Option<boardcraft_client::TableViewQuery>,
    board_revision: i64,
    view_revision: i64,
    search: String,
    filters: ViewFilters,
    pages: Vec<usize>,
    groups: HashMap<String, (usize, bool)>,
    selected_count: usize,
}

pub(super) struct BulkStatusProjection {
    query: Option<boardcraft_client::TableViewQuery>,
    layout: MainTableRead,
    columns: ColumnTable,
    windows: Vec<TableWindow>,
    groups: Vec<GroupSelection>,
    selected_rows: Vec<SavedItem>,
    search: String,
    filters: ViewFilters,
}

impl BulkStatusProjectionQuery {
    pub(super) async fn read(
        &self,
        binding: &session::Session,
        board: Uuid,
        saved: &[StatusCell],
    ) -> Result<BulkStatusProjection, EditError> {
        let (layout, columns) = if let Some(query) = &self.query {
            session::read_table_structure(binding, board, query).await?
        } else {
            refresh_filtered_structure(binding, board, &self.search, &self.filters).await?
        };
        let columns = columns.ok_or(EditError::PermissionDenied)?;
        if !layout.is_structure()
            || layout.revision() != self.board_revision
            || layout.view_revision() != self.view_revision
        {
            return Err(EditError::Conflict);
        }
        let count = if self.query.is_some() {
            layout
                .view_groups()
                .iter()
                .map(|group| group.total_count + group.subitem_count)
                .sum()
        } else {
            layout.groups().iter().map(|group| group.item_count()).sum()
        };
        let layout_ref = &layout;
        let columns_ref = &columns;
        let windows =
            futures::stream::iter(self.pages.iter().copied().filter(|&page| page < count))
                .map(|page| async move {
                    let len = WINDOW_ROWS.min(count - page);
                    let window = if let Some(query) = &self.query {
                        session::read_table_window(binding, board, query, page, len).await?
                    } else {
                        session::table_window_with_filters(
                            binding,
                            board,
                            page,
                            len,
                            &self.search,
                            &self.filters,
                        )
                        .await?
                    };
                    if window.offset != page
                        || window.items.len() != len
                        || !same_snapshot(layout_ref, columns_ref, &window)
                    {
                        return Err(EditError::Conflict);
                    }
                    Ok(window)
                })
                .buffered(4)
                .try_collect();
        let can_read_membership = self.query.is_some() || self.filters == ViewFilters::default();
        let group_counts = if self.query.is_some() {
            self.groups
                .keys()
                .map(|id| {
                    (
                        id.clone(),
                        layout
                            .view_groups()
                            .iter()
                            .find(|group| &group.id == id)
                            .map_or_else(
                                || {
                                    layout
                                        .view_groups()
                                        .iter()
                                        .map(|group| group.total_count + group.subitem_count)
                                        .sum()
                                },
                                |group| group.total_count + group.subitem_count,
                            ),
                    )
                })
                .collect::<Vec<_>>()
        } else {
            layout
                .groups()
                .iter()
                .map(|group| (group.id().to_owned(), group.item_count()))
                .collect()
        };
        let groups = group_counts.iter().filter(|(id, count)| {
            can_read_membership
                && self.groups.get(id).is_some_and(|&(previous, tracked)| {
                    tracked || (previous < *count && *count <= self.selected_count)
                })
        });
        let groups = futures::stream::iter(groups)
            .map(|(group, _)| async move {
                let result = if let Some(query) = &self.query {
                    session::read_table_group_selection(binding, board, query, group).await
                } else {
                    session::group_selection(binding, board, group, &self.search).await
                };
                match result {
                    Ok(read)
                        if read.board_revision == layout_ref.revision()
                            && read.view_revision == layout_ref.view_revision()
                            && read.search_revision == layout_ref.search_revision() =>
                    {
                        Ok(Some(read))
                    }
                    Ok(_) => Err(EditError::Conflict),
                    Err(EditError::InvalidDraft) => Ok(None),
                    Err(error) => Err(error),
                }
            })
            .buffered(4)
            .try_filter_map(|group| async { Ok(group) })
            .try_collect();
        let (windows, groups): (Vec<TableWindow>, Vec<GroupSelection>) =
            futures::try_join!(windows, groups)?;
        let loaded: HashMap<_, _> = windows
            .iter()
            .flat_map(|window| &window.items)
            .chain(groups.iter().flat_map(|group| &group.items))
            .map(|row| (row.id, row.revision))
            .collect();
        if saved.iter().any(|cell| {
            loaded
                .get(&cell.item_id)
                .is_some_and(|&revision| revision < cell.revision)
        }) {
            return Err(EditError::Conflict);
        }
        // A move can take a selected row beyond the refreshed pages and its original group.
        let selected_rows = futures::stream::iter(
            saved
                .iter()
                .filter(|cell| !loaded.contains_key(&cell.item_id)),
        )
        .map(|cell| async move {
            let row = session::table_item(binding, board, cell.item_id).await?;
            if row.id != cell.item_id || row.revision < cell.revision {
                return Err(EditError::Conflict);
            }
            Ok(row)
        })
        .buffer_unordered(4)
        .try_collect()
        .await?;
        Ok(BulkStatusProjection {
            query: self.query.clone(),
            layout,
            columns,
            windows,
            groups,
            selected_rows,
            search: self.search.clone(),
            filters: self.filters.clone(),
        })
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "The read result is moved directly into the table callback; boxing adds indirection to every row"
)]
pub(super) enum StatusRowRead {
    Present(MainTableRead, Box<TableWindow>),
    Removed(MainTableRead, ColumnTable, SavedItem),
}

impl StatusRowRead {
    pub(super) fn search_revision(&self) -> Option<Uuid> {
        match self {
            Self::Present(layout, _) | Self::Removed(layout, _, _) => layout.search_revision(),
        }
    }
}

impl ReorderedRows {
    pub(super) async fn read(
        &self,
        binding: &session::Session,
        board: Uuid,
    ) -> Result<(MainTableRead, Vec<TableWindow>), EditError> {
        let (next, columns) = refresh_structure(binding, board, "").await?;
        let columns = columns.ok_or(EditError::Transport)?;
        let mut offset = self.offset + self.affected.start;
        let mut queries = Vec::new();
        for run in self.slots[self.affected.clone()].chunk_by(|a, b| a.is_some() == b.is_some()) {
            for rows in run.chunks(WINDOW_ROWS) {
                if rows[0].is_some() {
                    queries.push((offset, rows));
                }
                offset += rows.len();
            }
        }
        let (revision, view, actor) = (next.revision(), next.view_revision(), columns.actor_id);
        let windows = futures::stream::iter(queries.into_iter().map(|(offset, ids)| async move {
            let window = session::table_window(binding, board, offset, ids.len(), "").await?;
            if window.offset != offset
                || window.board_revision != revision
                || window.view_revision != view
                || window.search_revision.is_some()
                || window.columns.actor_id != actor
                || window.columns.board_revision != revision
                || window
                    .items
                    .iter()
                    .map(|item| Some(item.id))
                    .ne(ids.iter().copied())
            {
                return Err(EditError::Conflict);
            }
            Ok(window)
        }))
        .buffered(4)
        .try_collect()
        .await?;
        Ok((next, windows))
    }
}

pub(super) async fn refresh_structure(
    binding: &session::Session,
    board: Uuid,
    search: &str,
) -> Result<(MainTableRead, Option<ColumnTable>), EditError> {
    refresh_filtered_structure(binding, board, search, &ViewFilters::default()).await
}

pub(super) async fn refresh_filtered_structure(
    binding: &session::Session,
    board: Uuid,
    search: &str,
    filters: &ViewFilters,
) -> Result<(MainTableRead, Option<ColumnTable>), EditError> {
    let (read, columns) =
        session::table_structure_with_filters(binding, board, search, filters).await?;
    if read.is_structure() && columns.is_none() {
        return Err(EditError::PermissionDenied);
    }
    if read.is_structure()
        && (search.is_empty() && *filters == ViewFilters::default())
            != read.search_revision().is_none()
    {
        return Err(EditError::Transport);
    }
    if columns
        .as_ref()
        .is_some_and(|columns| read.revision() != columns.board_revision)
    {
        return Err(EditError::Conflict);
    }
    Ok((read, columns))
}

pub(super) async fn read_item_append(
    binding: &session::Session,
    board: Uuid,
    item: Uuid,
    search: &str,
    filters: &ViewFilters,
    before: &HashMap<String, usize>,
) -> Result<(MainTableRead, Option<(String, TableWindow)>), EditError> {
    let (next, _) = refresh_filtered_structure(binding, board, search, filters).await?;
    let mut end = 0;
    let mut tail = None;
    for group in next.groups() {
        end += group.item_count();
        let Some(&count) = before.get(group.id()) else {
            return Err(EditError::Conflict);
        };
        if group.item_count() != count {
            if tail.is_some() || group.item_count() != count + 1 {
                return Err(EditError::Conflict);
            }
            tail = Some((group.id(), end - 1));
        }
    }
    let Some((group, ordinal)) = tail else {
        return Ok((next, None));
    };
    let window =
        session::table_window_with_filters(binding, board, ordinal, 1, search, filters).await?;
    if window.offset != ordinal || !matches!(window.items.as_slice(), [row] if row.id == item) {
        return Err(EditError::Conflict);
    }
    let group = group.to_owned();
    Ok((next, Some((group, window))))
}

pub(super) async fn read_changed_row(
    binding: &session::Session,
    board: Uuid,
    ordinal: usize,
    search: &str,
    filters: &ViewFilters,
    query: Option<&boardcraft_client::TableViewQuery>,
) -> Result<(MainTableRead, TableWindow), EditError> {
    let (layout, _, window) =
        read_changed_row_window(binding, board, ordinal, search, filters, query).await?;
    if window.items.is_empty() {
        return Err(EditError::Conflict);
    }
    Ok((layout, window))
}

async fn read_changed_row_window(
    binding: &session::Session,
    board: Uuid,
    ordinal: usize,
    search: &str,
    filters: &ViewFilters,
    query: Option<&boardcraft_client::TableViewQuery>,
) -> Result<(MainTableRead, ColumnTable, TableWindow), EditError> {
    let ((read, columns), row) = if let Some(query) = query {
        futures::try_join!(
            session::read_table_structure(binding, board, query),
            session::read_table_window(binding, board, query, ordinal, 1)
        )?
    } else {
        futures::try_join!(
            refresh_filtered_structure(binding, board, search, filters),
            session::table_window_with_filters(binding, board, ordinal, 1, search, filters)
        )?
    };
    let columns = columns.ok_or(EditError::Transport)?;
    if row.offset != ordinal || row.items.len() > 1 || !same_snapshot(&read, &columns, &row) {
        return Err(EditError::Conflict);
    }
    Ok((read, columns, row))
}

fn same_snapshot(layout: &MainTableRead, columns: &ColumnTable, window: &TableWindow) -> bool {
    window.board_revision == layout.revision()
        && window.view_revision == layout.view_revision()
        && window.search_revision == layout.search_revision()
        && window.columns.actor_id == columns.actor_id
        && window.columns.board_revision == layout.revision()
}

pub(super) async fn read_projected_saved_row(
    binding: &session::Session,
    board: Uuid,
    item: Uuid,
    ordinal: usize,
    search: &str,
    filters: &ViewFilters,
    query: Option<&boardcraft_client::TableViewQuery>,
) -> Result<StatusRowRead, EditError> {
    if let Some(query) = query {
        // The host publishes its projection cache only after commit. Starting
        // both requests together can build the same large projection twice.
        let (layout, columns) = session::read_table_structure(binding, board, query).await?;
        let columns = columns.ok_or(EditError::PermissionDenied)?;
        let exact = session::read_projected_table_item(binding, board, query, item).await?;
        if !same_snapshot(&layout, &columns, &exact) {
            return Err(EditError::Conflict);
        }
        return match exact.items.as_slice() {
            [saved] if saved.id == item => Ok(StatusRowRead::Present(layout, Box::new(exact))),
            [] if exact.offset == 0 => Ok(StatusRowRead::Removed(
                layout,
                columns,
                session::table_item(binding, board, item).await?,
            )),
            _ => Err(EditError::Transport),
        };
    }
    let (layout, columns, window) =
        read_changed_row_window(binding, board, ordinal, search, filters, None).await?;
    if matches!(window.items.as_slice(), [saved] if saved.id == item) {
        return Ok(StatusRowRead::Present(layout, Box::new(window)));
    }
    let exact = session::projected_table_item(binding, board, item, search, filters).await?;
    if !same_snapshot(&layout, &columns, &exact) {
        return Err(EditError::Conflict);
    }
    match exact.items.as_slice() {
        [saved] if saved.id == item => Ok(StatusRowRead::Present(layout, Box::new(exact))),
        [] if exact.offset == 0 => {
            let saved = session::table_item(binding, board, item).await?;
            Ok(StatusRowRead::Removed(layout, columns, saved))
        }
        _ => Err(EditError::Conflict),
    }
}

pub(super) async fn filtered_snapshot(
    binding: &session::Session,
    board: Uuid,
    search: &str,
    filters: &ViewFilters,
) -> Result<(MainTableRead, ColumnTable, Option<TableWindow>), EditError> {
    let (read, columns) = refresh_filtered_structure(binding, board, search, filters).await?;
    let columns = columns.ok_or(EditError::Transport)?;
    let first = first_projection_window(binding, board, search, filters, &read, &columns).await?;
    Ok((read, columns, first))
}

pub(super) async fn first_projection_window(
    binding: &session::Session,
    board: Uuid,
    search: &str,
    filters: &ViewFilters,
    read: &MainTableRead,
    columns: &ColumnTable,
) -> Result<Option<TableWindow>, EditError> {
    let count = read
        .groups()
        .iter()
        .map(|group| group.item_count())
        .sum::<usize>();
    let limit = WINDOW_ROWS.min(count);
    if limit == 0 {
        return Ok(None);
    }
    let first =
        session::table_window_with_filters(binding, board, 0, limit, search, filters).await?;
    if first.offset != 0
        || first.board_revision != read.revision()
        || first.view_revision != read.view_revision()
        || first.search_revision != read.search_revision()
        || first.columns.actor_id != columns.actor_id
        || first.columns.board_revision != read.revision()
        || first.items.len() != limit
    {
        return Err(EditError::Conflict);
    }
    Ok(Some(first))
}

pub(super) async fn refresh_snapshot(
    binding: &session::Session,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(MainTableRead, ColumnTable, Option<StatusTable>), EditError> {
    let (read, columns, status) = futures::join!(
        session::table(binding, board, executor),
        session::read_columns(binding, board, executor),
        session::read_status(binding, board, executor),
    );
    let read = read?;
    let columns = columns?;
    if read.revision() != columns.board_revision {
        return Err(EditError::Conflict);
    }
    let status = if columns
        .columns
        .iter()
        .any(|column| column.kind == ColumnKind::Status)
    {
        Some(status?)
    } else {
        None
    };
    Ok((read, columns, status))
}

#[derive(Default)]
pub(super) struct RowWindows {
    generation: u64,
    slots: Vec<Option<Uuid>>,
    requests: HashMap<usize, Task<()>>,
    failed: HashSet<usize>,
    visible: Option<(usize, usize)>,
    visible_pages: Vec<usize>,
    scrolling_up: bool,
}

impl RowWindows {
    pub(super) fn include_loaded_pages(&self, pages: &mut Vec<usize>) {
        pages.extend(
            self.slots
                .chunks(WINDOW_ROWS)
                .enumerate()
                .filter(|(_, rows)| rows.iter().any(Option::is_some))
                .map(|(page, _)| page * WINDOW_ROWS),
        );
        pages.sort_unstable();
        pages.dedup();
    }

    pub(super) fn visible_pages(&self) -> &[usize] {
        &self.visible_pages
    }

    pub(super) fn used(&self) -> bool {
        !self.slots.is_empty()
    }

    pub(super) fn load_failed(&self) -> bool {
        self.visible_pages
            .iter()
            .any(|offset| self.failed.contains(offset))
    }

    pub(super) fn item_ordinal(&self, item: Uuid) -> Option<usize> {
        self.slots.iter().position(|id| *id == Some(item))
    }

    pub(super) fn retry(&mut self) {
        self.failed.clear();
        self.visible = None;
    }

    fn needs(&self, offset: usize) -> bool {
        self.slots
            .get(offset..(offset + WINDOW_ROWS).min(self.slots.len()))
            .is_some_and(|slots| slots.iter().any(Option::is_none))
            && !self.failed.contains(&offset)
            && !self.requests.contains_key(&offset)
    }

    fn next_pages(
        &self,
        visible: Option<(usize, usize)>,
        pages: &[usize],
        scrolling_up: bool,
    ) -> Vec<usize> {
        let mut next = Vec::new();
        let current = self
            .requests
            .keys()
            .filter(|offset| pages.contains(offset))
            .count();
        let capacity = if self.visible_pages.is_empty() {
            MAX_ROW_REQUESTS
        } else {
            MAX_JUMP_REQUESTS
        };
        let available = MAX_ROW_REQUESTS
            .saturating_sub(current)
            .min(capacity.saturating_sub(self.requests.len()));
        for &page in pages {
            if next.len() == available {
                return next;
            }
            if self.needs(page) && !next.contains(&page) {
                next.push(page);
            }
        }
        if next.len() + self.requests.len() < MAX_ROW_REQUESTS
            && (next.is_empty() || self.visible.is_none())
            && let Some((first, last)) = visible
        {
            let adjacent = if scrolling_up {
                let page = first / WINDOW_ROWS * WINDOW_ROWS;
                (first - page < PREFETCH_ROWS)
                    .then(|| page.checked_sub(WINDOW_ROWS))
                    .flatten()
            } else {
                ((last + PREFETCH_ROWS) / WINDOW_ROWS > last / WINDOW_ROWS)
                    .then_some((last / WINDOW_ROWS + 1) * WINDOW_ROWS)
            };
            if let Some(page) = adjacent
                && self.needs(page)
                && !next.contains(&page)
            {
                next.push(page);
            }
        }
        next
    }

    fn cancel_reads(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.requests.clear();
        self.failed.clear();
    }

    pub(super) fn invalidate(&mut self) {
        self.cancel_reads();
        self.visible = None;
        self.visible_pages.clear();
        self.scrolling_up = false;
    }
}

impl Table {
    pub(super) fn accept_status_label_revisions(
        &mut self,
        column: Uuid,
        revisions: StatusLabelRevisions,
    ) {
        let Some(columns) = &mut self.columns.accepted else {
            return;
        };
        let Some(definition) = columns
            .columns
            .iter_mut()
            .find(|current| current.id == column && current.kind == ColumnKind::Status)
        else {
            return;
        };
        if columns.board_revision != revisions.previous_board_revision
            || definition.revision != revisions.previous_column_revision
            || !self.read.accept_status_label_revisions(&revisions)
        {
            return;
        }
        definition.revision = revisions.column_revision;
        columns.board_revision = revisions.board_revision;
        if revisions.board_revision != revisions.previous_board_revision {
            // Keep cached rows and their scroll positions; discard pending
            // pages so rows from the previous revision are not appended.
            self.row_windows.invalidate();
        }
    }

    pub(crate) fn refresh_imported_item(
        &mut self,
        item: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accepted_table_query.is_some() {
            self.refresh_item_derived(item, 1, None, w, cx);
            return;
        }
        if !self.read.is_structure() {
            self.reload(w, cx);
            return;
        }
        let Some(ordinal) = self.row_windows.item_ordinal(item) else {
            if self.read.search_revision().is_some() {
                self.reload(w, cx);
            } else {
                self.row_windows.invalidate();
                cx.notify();
            }
            return;
        };
        let (binding, board) = (self.binding.clone(), self.board);
        let search = self.window_search().to_owned();
        let filters = self.view_filters.clone();
        let projection = self.read.search_revision();
        self.saves.retain(|task| !task.is_ready());
        self.saves.push(cx.spawn_in(w, async move |table, cx| {
            let result =
                read_projected_saved_row(&binding, board, item, ordinal, &search, &filters, None)
                    .await;
            let _ = table.update_in(cx, |table, w, cx| {
                if table.board != board
                    || table.window_search() != search
                    || table.view_filters != filters
                {
                    return;
                }
                let accepted = match result {
                    Ok(row) => {
                        let current = table.read.search_revision();
                        if current != projection && row.search_revision() != current {
                            return;
                        }
                        match row {
                            StatusRowRead::Present(layout, window) => {
                                table.accept_changed_row(item, 1, layout, *window, w, cx)
                            }
                            StatusRowRead::Removed(layout, columns, saved) => table
                                .accept_status_removal(
                                    item,
                                    saved.revision,
                                    layout,
                                    columns,
                                    saved,
                                    w,
                                    cx,
                                ),
                        }
                    }
                    Err(error @ (EditError::PermissionDenied | EditError::SessionRejected)) => {
                        cx.emit(AccessLost(error));
                        return;
                    }
                    Err(_) => false,
                };
                if !accepted {
                    table.reconcile = true;
                    table.message = "Imported. Reload the board to see the current results.";
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn status_row_query(&self, item: Uuid) -> Option<(usize, String)> {
        if !self.read.is_structure() {
            return None;
        }
        let ordinal = self.row_windows.item_ordinal(item)?;
        Some((ordinal, self.window_search().to_owned()))
    }

    pub(super) fn bulk_status_projection_query(&self) -> Option<BulkStatusProjectionQuery> {
        if !self.read.is_structure() {
            return None;
        }
        let mut pages: Vec<_> = self.row_windows.requests.keys().copied().collect();
        pages.extend(self.row_windows.visible_pages.iter().copied());
        self.row_windows.include_loaded_pages(&mut pages);
        Some(BulkStatusProjectionQuery {
            query: self.accepted_table_query.clone(),
            board_revision: self.read.revision(),
            view_revision: self.read.view_revision(),
            search: self.window_search().to_owned(),
            filters: self.view_filters.clone(),
            pages,
            groups: self
                .presented_groups()
                .iter()
                .map(|group| {
                    (
                        group.id().to_owned(),
                        (
                            group.item_count(),
                            self.selection_groups.contains_key(group.id()),
                        ),
                    )
                })
                .collect(),
            selected_count: self.selection.len(),
        })
    }

    pub(super) fn accept_bulk_status_projection(
        &mut self,
        projection: BulkStatusProjection,
        checked_rows: Vec<SavedItem>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let BulkStatusProjection {
            query,
            mut layout,
            mut columns,
            mut windows,
            groups,
            selected_rows,
            search,
            filters,
        } = projection;
        if let Some(query) = &query {
            if self.accepted_table_query.as_ref() != Some(query) {
                return false;
            }
            if !self.merge_projected_pages(&layout, &columns, &mut windows, w, cx) {
                if !self.accept_table_view(layout, columns, None, query, w, cx) {
                    return false;
                }
                for window in windows {
                    self.accept_row_window(window, w, cx);
                }
            }
            self.selection_groups = groups
                .iter()
                .map(|group| {
                    (
                        group.group_id.clone(),
                        group.items.iter().map(|item| item.id).collect(),
                    )
                })
                .collect();
            for item in groups
                .into_iter()
                .flat_map(|group| group.items)
                .chain(selected_rows)
                .chain(checked_rows)
            {
                if self.selection.contains(&item.id) {
                    self.selection_records.insert(item.id, item);
                }
            }
            return true;
        }
        if search != self.window_search()
            || filters != self.view_filters
            || layout.revision() != self.read.revision()
            || layout.view_revision() != self.read.view_revision()
            || layout.is_editable() != self.read.is_editable()
            || layout.is_manageable() != self.read.is_manageable()
            || layout.groups().len() != self.presented_groups().len()
            || layout
                .groups()
                .iter()
                .zip(self.presented_groups())
                .any(|(new, old)| {
                    new.id() != old.id()
                        || new.revision() != old.revision()
                        || new.is_collapsed() != old.is_collapsed()
                        || new.name() != old.name()
                        || new.colour() != old.colour()
                })
            || self.columns.accepted.as_ref().is_none_or(|current| {
                current.actor_id != columns.actor_id
                    || current.board_revision != columns.board_revision
            })
        {
            return false;
        }

        let count = layout.groups().iter().map(|group| group.item_count()).sum();
        let mut slots = vec![None; count];
        let mut accepted = HashMap::new();
        let mut status: Option<StatusTable> = None;
        let revisions: HashMap<_, _> = self
            .presented_groups()
            .iter()
            .flat_map(|group| group.items())
            .map(|item| (item.id, item.revision))
            .collect();
        for window in windows {
            let end = window.offset + window.items.len();
            for (slot, item) in slots[window.offset..end].iter_mut().zip(window.items) {
                *slot = Some(item.id);
                if revisions
                    .get(&item.id)
                    .is_some_and(|&old| old > item.revision)
                    || accepted.insert(item.id, item).is_some()
                {
                    return false;
                }
            }
            columns.cells.extend(window.columns.cells);
            if let Some(incoming) = window.status {
                if let Some(current) = &mut status {
                    if current.column_id != incoming.column_id
                        || current.choices != incoming.choices
                    {
                        return false;
                    }
                    current.cells.extend(incoming.cells);
                } else {
                    status = Some(incoming);
                }
            }
        }

        let mut members = HashSet::new();
        if groups.iter().flat_map(|group| &group.items).any(|item| {
            !members.insert(item.id) || accepted.get(&item.id).is_some_and(|window| window != item)
        }) {
            return false;
        }

        let mut offset = 0;
        let group_counts: Vec<_> = layout
            .groups()
            .iter()
            .map(|group| (group.id().to_owned(), group.item_count()))
            .collect();
        for (group, count) in group_counts {
            let end = offset + count;
            let rows = slots[offset..end]
                .iter()
                .flatten()
                .map(|id| accepted[id].clone())
                .collect();
            layout.replace_loaded_items(&group, rows);
            offset = end;
        }
        self.read = layout;
        self.row_windows.invalidate();
        self.row_windows.slots = slots;

        let selected: HashSet<_> = self.selection.iter().copied().collect();
        self.selection_groups = groups
            .iter()
            .map(|group| {
                (
                    group.group_id.clone(),
                    group.items.iter().map(|item| item.id).collect(),
                )
            })
            .collect();
        for item in groups
            .into_iter()
            .flat_map(|group| group.items)
            .chain(selected_rows)
            .chain(checked_rows)
        {
            if selected.contains(&item.id)
                && self
                    .selection_records
                    .get(&item.id)
                    .is_none_or(|old| old.revision <= item.revision)
            {
                self.selection_records.insert(item.id, item);
            }
        }
        for item in accepted.into_values() {
            if selected.contains(&item.id)
                && self
                    .selection_records
                    .get(&item.id)
                    .is_none_or(|old| old.revision <= item.revision)
            {
                self.selection_records.insert(item.id, item.clone());
            }
            if let Some(existing) = self.rows.get(&item.id) {
                existing.update(cx, |row, cx| row.sync(&item, self.read.is_editable(), cx));
            } else {
                self.retain_name_row(&item, w, cx);
            }
        }
        for group in self.presented_groups() {
            if let Some(drag) = self.row_drags.get(group.id()) {
                let mut drag = drag.borrow_mut();
                drag.cancel();
                drag.set_order(group.items().iter().map(|item| item.id.to_string().into()));
            }
        }
        self.accept_window_cells(columns, status, w, cx);
        true
    }

    // A new snapshot token need not mean new row positions. Validate the
    // entire batch before touching an editor or discarding any cached page.
    pub(super) fn merge_projected_pages(
        &mut self,
        layout: &MainTableRead,
        columns: &ColumnTable,
        windows: &mut Vec<TableWindow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read.view_groups() != layout.view_groups()
            || self.read.saved_view() != layout.saved_view()
            || !self.can_merge_column_page(columns)
            || windows.iter().map(|page| page.items.len()).sum::<usize>()
                != self.row_windows.slots.iter().flatten().count()
            || windows.iter().any(|page| {
                !self.can_merge_column_page(&page.columns)
                    || page
                        .items
                        .iter()
                        .enumerate()
                        .any(|(i, row)| self.loaded_item(page.offset + i) != Some(row.id))
            })
            || !self.read.accept_item_update(layout)
        {
            return false;
        }
        self.row_windows.cancel_reads();
        let current: HashMap<_, _> = self
            .presented_groups()
            .iter()
            .flat_map(|g| g.items())
            .map(|row| (row.id, row))
            .collect();
        let changed: Vec<_> = windows
            .iter()
            .flat_map(|page| &page.items)
            .filter(|row| {
                current
                    .get(&row.id)
                    .is_some_and(|old| old.revision <= row.revision && *old != *row)
            })
            .cloned()
            .collect();
        for row in changed {
            self.sync_projected_row(&row, cx);
        }
        for mut page in windows.drain(..) {
            page.columns
                .cells
                .retain(|cell| self.accepted_value(cell.column_id, cell.item_id) != Some(cell));
            self.accept_page_cells(page.columns, page.status, w, cx);
        }
        true
    }

    fn sync_projected_row(&mut self, saved: &SavedItem, cx: &mut Context<Self>) {
        if let Some(groups) = &mut self.presented_groups {
            for group in groups {
                if group.update_loaded_item(saved) {
                    break;
                }
            }
        } else {
            self.read.accept_item_name(saved);
        }
        if let Some(editor) = self.rows.get(&saved.id) {
            editor.update(cx, |editor, cx| {
                editor.sync(saved, self.read.is_editable(), cx)
            });
        }
        if let Some(record) = self.selection_records.get_mut(&saved.id) {
            *record = saved.clone();
        }
    }

    pub(super) fn accept_changed_row(
        &mut self,
        item: Uuid,
        minimum_revision: i64,
        layout: MainTableRead,
        window: TableWindow,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let [saved] = window.items.as_slice() else {
            return false;
        };
        if self.accepted_table_query.is_some() {
            if saved.id != item
                || saved.revision < minimum_revision
                || !same_snapshot(&layout, &window.columns, &window)
            {
                return false;
            }
            // A projected cell write can change the snapshot token without
            // changing row placement. Keep loaded pages and their editors.
            let current = self
                .presented_groups()
                .iter()
                .flat_map(|g| g.items())
                .find(|row| row.id == item);
            if current.is_some_and(|row| row.revision > saved.revision) {
                return true;
            }
            let previous = self.read.search_revision();
            let in_place = current.is_some()
                && self.loaded_item(window.offset) == Some(item)
                && self.read.view_groups() == layout.view_groups()
                && self.read.saved_view() == layout.saved_view()
                && self.can_merge_column_page(&window.columns)
                && self.read.accept_item_update(&layout);
            if in_place {
                self.sync_projected_row(saved, cx);
                if previous != self.read.search_revision() {
                    self.row_windows.cancel_reads();
                }
                self.accept_page_cells(window.columns, window.status, w, cx);
                return true;
            }
            if let Some(editor) = self.rows.get(&item) {
                editor.update(cx, |editor, cx| {
                    editor.sync(saved, self.read.is_editable(), cx)
                });
            } else {
                self.retain_name_row(saved, w, cx);
            }
            if let Some(record) = self.selection_records.get_mut(&item) {
                *record = saved.clone();
            }
            self.accept_page_cells(window.columns, window.status, w, cx);
            self.refresh_projection(w, cx);
            return true;
        }
        let current = self
            .presented_groups()
            .iter()
            .flat_map(|group| group.items())
            .find(|row| row.id == item);
        if current.is_none_or(|row| saved.revision < row.revision.max(minimum_revision))
            || saved.id != item
            || window.board_revision != self.read.revision()
            || window.view_revision != self.read.view_revision()
            || window.search_revision != layout.search_revision()
            || self.columns.accepted.as_ref().is_some_and(|columns| {
                window.columns.actor_id != columns.actor_id
                    || window.columns.board_revision != columns.board_revision
            })
        {
            return false;
        }
        let previous_search_revision = self.read.search_revision();
        if self.loaded_item(window.offset) == Some(item) && self.read.accept_item_update(&layout) {
            if previous_search_revision != self.read.search_revision() {
                self.row_windows.invalidate();
            }
            self.read.accept_item_name(saved);
        } else if !self.accept_row_move(&layout, saved, window.offset) {
            return false;
        }
        if let Some(selected) = self.selection_records.get_mut(&item) {
            selected.clone_from(saved);
        }
        if let Some(editor) = self.rows.get(&item) {
            editor.update(cx, |editor, cx| {
                editor.sync(saved, self.read.is_editable(), cx)
            });
        }
        self.accept_page_cells(window.columns, window.status, w, cx);
        true
    }

    fn accept_row_move(
        &mut self,
        layout: &MainTableRead,
        saved: &SavedItem,
        offset: usize,
    ) -> bool {
        let Some(previous_offset) = self.row_windows.item_ordinal(saved.id) else {
            return false;
        };
        let Some(source) = self
            .presented_groups()
            .iter()
            .find(|group| group.items().iter().any(|row| row.id == saved.id))
            .map(|group| group.id().to_owned())
        else {
            return false;
        };
        if offset >= self.row_windows.slots.len() {
            return false;
        }
        let mut end = 0;
        let Some((destination, extent)) = layout.groups().iter().find_map(|group| {
            let start = end;
            end += group.item_count();
            (start..end)
                .contains(&offset)
                .then(|| (group.id(), start..end))
        }) else {
            return false;
        };
        if !self
            .read
            .accept_projected_item_move(layout, &source, destination, saved)
        {
            return false;
        }

        self.row_windows.slots.remove(previous_offset);
        self.row_windows.slots.insert(offset, Some(saved.id));
        self.row_windows.invalidate();
        let mut destination_rows: HashMap<_, _> = self
            .presented_groups()
            .iter()
            .filter(|group| group.id() == destination)
            .flat_map(|group| group.items())
            .map(|row| (row.id, row.clone()))
            .collect();
        let ordered = self.row_windows.slots[extent]
            .iter()
            .flatten()
            .filter_map(|id| destination_rows.remove(id))
            .collect();
        self.read.replace_loaded_items(destination, ordered);

        let was_group_member = self
            .selection_groups
            .get_mut(&source)
            .map(|members| members.remove(&saved.id));
        if was_group_member.is_none() {
            self.selection_groups.remove(destination);
        } else if was_group_member == Some(true)
            && let Some(members) = self.selection_groups.get_mut(destination)
        {
            members.insert(saved.id);
        }
        for group in self
            .presented_groups()
            .iter()
            .filter(|group| [source.as_str(), destination].contains(&group.id()))
        {
            if let Some(drag) = self.row_drags.get(group.id()) {
                let mut drag = drag.borrow_mut();
                drag.cancel();
                drag.set_order(group.items().iter().map(|item| item.id.to_string().into()));
            }
        }
        true
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The GPUI helper keeps its explicit layout, state and context inputs in one call"
    )]
    pub(super) fn accept_status_removal(
        &mut self,
        item: Uuid,
        minimum_revision: i64,
        layout: MainTableRead,
        columns: ColumnTable,
        saved: SavedItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.accepted_table_query.is_some() {
            if saved.id != item
                || saved.revision < minimum_revision
                || layout.saved_view().map(|view| view.id)
                    != self.read.saved_view().map(|view| view.id)
            {
                return false;
            }
            if let Some(record) = self.selection_records.get_mut(&item) {
                *record = saved;
            }
            self.refresh_projection(w, cx);
            return true;
        }
        let Some(ordinal) = self.row_windows.item_ordinal(item) else {
            return false;
        };
        let Some((group, cached_revision)) = self.presented_groups().iter().find_map(|group| {
            group
                .items()
                .iter()
                .find(|row| row.id == item)
                .map(|row| (group.id().to_owned(), row.revision))
        }) else {
            return false;
        };
        if saved.id != item
            || saved.revision < minimum_revision.max(cached_revision)
            || self.columns.accepted.as_ref().is_none_or(|current| {
                current.actor_id != columns.actor_id
                    || current.board_revision != columns.board_revision
            })
            || !self
                .read
                .accept_projected_item_removal(&layout, &group, item)
        {
            return false;
        }
        self.row_windows.slots.remove(ordinal);
        self.row_windows.invalidate();
        if let Some(selected) = self.selection_records.get_mut(&item) {
            *selected = saved.clone();
        }
        if let Some(members) = self.selection_groups.get_mut(&group) {
            members.remove(&item);
        }
        if let Some(editor) = self.rows.get(&item) {
            editor.update(cx, |editor, cx| {
                editor.sync(&saved, self.read.is_editable(), cx)
            });
        }
        self.cancel_result_drag();
        true
    }

    pub(super) fn reordered_rows(
        &self,
        group: &str,
        item: Uuid,
        anchor: Uuid,
        after: bool,
    ) -> Option<ReorderedRows> {
        if self.read.is_name_only()
            || !self.read.is_editable()
            || !self.window_search().is_empty()
            || self.view_filters != ViewFilters::default()
            || item == anchor
        {
            return None;
        }
        let mut offset = 0;
        let group = self.presented_groups().iter().find(|entry| {
            if entry.id() == group {
                return true;
            }
            offset += entry.item_count();
            false
        })?;
        let mut slots = if self.read.is_structure() {
            self.row_windows
                .slots
                .get(offset..offset + group.item_count())?
                .to_vec()
        } else {
            group.items().iter().map(|item| Some(item.id)).collect()
        };
        let from = slots.iter().position(|slot| *slot == Some(item))?;
        let anchor = slots.iter().position(|slot| *slot == Some(anchor))?;
        let to = anchor - usize::from(from < anchor) + usize::from(after);
        if from == to {
            return None;
        }
        let affected = from.min(to)..from.max(to) + 1;
        if from < to {
            slots[affected.clone()].rotate_left(1);
        } else {
            slots[affected.clone()].rotate_right(1);
        }
        Some(ReorderedRows {
            group: group.id().into(),
            offset,
            slots,
            affected,
        })
    }

    pub(super) fn apply_item_reorder(
        &mut self,
        order: ReorderedRows,
        next: MainTableRead,
        windows: Vec<TableWindow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut windows = windows.into_iter();
        let Some(mut first) = windows.next() else {
            return false;
        };
        let Some(group) = self
            .presented_groups()
            .iter()
            .find(|group| group.id() == order.group)
        else {
            return false;
        };
        let mut accepted: HashMap<_, _> = group
            .items()
            .iter()
            .map(|item| (item.id, item.clone()))
            .collect();
        if self
            .columns
            .accepted
            .as_ref()
            .is_some_and(|columns| columns.actor_id != first.columns.actor_id)
            || !self.read.accept_item_reorder(&next)
        {
            return false;
        }
        for window in windows {
            first.items.extend(window.items);
            first.columns.cells.extend(window.columns.cells);
            if let (Some(previous), Some(current)) = (&mut first.status, window.status) {
                previous.cells.extend(current.cells);
            }
        }
        for item in first.items {
            let row = accepted.entry(item.id).or_insert_with(|| item.clone());
            if row.revision <= item.revision {
                *row = item;
            }
            if let Some(selected) = self.selection_records.get_mut(&row.id) {
                selected.clone_from(row);
            }
            if let Some(existing) = self.rows.get(&row.id) {
                existing.update(cx, |existing, cx| {
                    existing.sync(row, self.read.is_editable(), cx)
                });
            } else {
                self.retain_name_row(row, w, cx);
            }
        }
        if self.read.is_structure() {
            self.row_windows.slots[order.offset..order.offset + order.slots.len()]
                .copy_from_slice(&order.slots);
        }
        let rows: Vec<_> = order
            .slots
            .iter()
            .flatten()
            .filter_map(|item| accepted.remove(item))
            .collect();
        if let Some(drag) = self.row_drags.get(&order.group) {
            drag.borrow_mut()
                .set_order(rows.iter().map(|item| item.id.to_string().into()));
        }
        self.read.replace_loaded_items(&order.group, rows);
        self.accept_page_cells(first.columns, first.status, w, cx);
        true
    }

    pub(super) fn loaded_item(&self, ordinal: usize) -> Option<Uuid> {
        self.row_windows.slots.get(ordinal).copied().flatten()
    }

    pub(super) fn loaded_range(&self, anchor: Uuid, item: Uuid) -> Option<Vec<Uuid>> {
        let a = self.row_windows.item_ordinal(anchor)?;
        let b = self.row_windows.item_ordinal(item)?;
        self.row_windows.slots[a.min(b)..=a.max(b)]
            .iter()
            .copied()
            .collect()
    }

    pub(super) fn begin_row_windows(
        &mut self,
        mut initial: Option<InitialRows>,
        first: Option<TableWindow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read.is_structure() {
            return;
        }
        // The mount supplies column definitions without cells. Index them once
        // here so each arriving page merges instead of rebuilding the index.
        self.prepare_column_pages(w, cx);
        let count = self
            .presented_groups()
            .iter()
            .map(|group| group.item_count())
            .sum();
        // An archive or restore shifts the positions even for unchanged items.
        self.row_windows.invalidate();
        self.row_windows.slots.clear();
        self.row_windows.slots.resize(count, None);
        if let Some(first) = first {
            self.accept_row_window(first, w, cx);
        }
        let mut offset = 0;
        for group in self.presented_groups() {
            if group.item_count() > 0 && !self.folded(group.id(), group.is_collapsed()) {
                let page = offset / WINDOW_ROWS * WINDOW_ROWS;
                self.request_row_window(page, if page == 0 { initial.take() } else { None }, w, cx);
                break;
            }
            offset += group.item_count();
        }
    }

    pub(super) fn observe_visible_ordinals(
        &self,
        ordinals: impl Iterator<Item = usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read.is_structure() || self.pending {
            return;
        }
        let mut visible = None;
        let mut pages = Vec::new();
        for ordinal in ordinals {
            let range = visible.get_or_insert((ordinal, ordinal));
            range.1 = ordinal;
            let offset = ordinal / WINDOW_ROWS * WINDOW_ROWS;
            if pages.last() != Some(&offset) {
                pages.push(offset);
            }
        }
        let windows = &self.row_windows;
        let scrolling_up = match (windows.visible, visible) {
            (Some((before, _)), Some((first, _))) if first != before => first < before,
            _ => windows.scrolling_up,
        };
        // Reserve capacity for the destination of a scrollbar jump.
        let next = windows.next_pages(visible, &pages, scrolling_up);
        if windows.visible == visible && windows.visible_pages == pages && next.is_empty() {
            return;
        }
        let generation = windows.generation;
        let table = cx.weak_entity();
        w.defer(cx, move |w, cx| {
            let _ = table.update(cx, |table, cx| {
                if table.row_windows.generation != generation
                    || !table.read.is_structure()
                    || table.pending
                {
                    return;
                }
                let failed = table.row_windows.load_failed();
                table.row_windows.visible = visible;
                table.row_windows.visible_pages = pages;
                table.row_windows.scrolling_up = scrolling_up;
                if failed != table.row_windows.load_failed() {
                    cx.notify();
                }
                table.request_visible_pages(w, cx);
            });
        });
    }

    fn request_visible_pages(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let windows = &self.row_windows;
        for offset in windows.next_pages(
            windows.visible,
            &windows.visible_pages,
            windows.scrolling_up,
        ) {
            self.request_row_window(offset, None, w, cx);
        }
    }

    fn request_row_window(
        &mut self,
        offset: usize,
        initial: Option<InitialRows>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.row_windows.requests.len() >= MAX_JUMP_REQUESTS || !self.row_windows.needs(offset) {
            return;
        }
        let generation = self.row_windows.generation;
        let (binding, board, search) = (
            self.binding.clone(),
            self.board,
            self.window_search().to_owned(),
        );
        let filters = self.view_filters.clone();
        let query = self.accepted_table_query.clone();
        let projected = self.read.search_revision().is_some();
        let page = &self.row_windows.slots
            [offset..(offset + WINDOW_ROWS).min(self.row_windows.slots.len())];
        let first_missing = page
            .iter()
            .position(Option::is_none)
            .expect("missing board row");
        let start = offset + first_missing;
        let limit = page[first_missing..]
            .iter()
            .take_while(|slot| slot.is_none())
            .count();
        let task = cx.spawn_in(w, async move |table, cx| {
            let result = match initial {
                Some(initial) => initial.await,
                None => {
                    if let Some(query) = &query {
                        session::read_table_window(&binding, board, query, start, limit).await
                    } else {
                        session::table_window_with_filters(
                            &binding, board, start, limit, &search, &filters,
                        )
                        .await
                    }
                }
            };
            let _ = table.update_in(cx, |table, w, cx| {
                if table.row_windows.generation != generation || !table.read.is_structure() {
                    return;
                }
                table.row_windows.requests.remove(&offset);
                // A fast drag can cross hundreds of rows in one network round
                // trip. Skip constructing controls for pages left far behind.
                let visible = &table.row_windows.visible_pages;
                if result.is_ok()
                    && !visible.is_empty()
                    && !visible
                        .iter()
                        .any(|page| page.abs_diff(offset) <= WINDOW_ROWS)
                {
                    if !table.pending {
                        table.request_visible_pages(w, cx);
                    }
                    return;
                }
                match result {
                    Ok(window)
                        if window.offset == start && table.window_matches(&window, limit) =>
                    {
                        table.accept_row_window(window, w, cx);
                        if !table.pending {
                            table.request_visible_pages(w, cx);
                        }
                    }
                    Ok(_) if !projected => table.reload(w, cx),
                    Ok(_) => {
                        table.row_windows.failed.insert(offset);
                    }
                    Err(
                        error @ (EditError::PermissionDenied
                        | EditError::SessionRejected
                        | EditError::Missing),
                    ) => {
                        cx.emit(AccessLost(error));
                    }
                    Err(_) => {
                        table.row_windows.failed.insert(offset);
                    }
                }
                cx.notify();
            });
        });
        self.row_windows.requests.insert(offset, task);
    }

    pub(super) fn apply_item_append(
        &mut self,
        next: MainTableRead,
        appended: Option<(String, TableWindow)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((group, window)) = appended else {
            return self.read.accept_item_append(&next, None);
        };
        let [item] = window.items.as_slice() else {
            return false;
        };
        if window.board_revision != next.revision()
            || window.view_revision != next.view_revision()
            || window.search_revision != next.search_revision()
            || self.columns.accepted.as_ref().is_some_and(|columns| {
                window.columns.actor_id != columns.actor_id
                    || window.columns.board_revision != columns.board_revision
            })
            || (self.read.is_structure() && window.offset > self.row_windows.slots.len())
            || !self.read.accept_item_append(&next, Some((&group, item)))
        {
            return false;
        }
        if let Some(members) = self.selection_groups.get_mut(&group) {
            members.insert(item.id);
        }
        if self.read.is_structure() {
            self.row_windows.slots.insert(window.offset, None);
            self.accept_row_window(window, w, cx);
        } else {
            self.retain_name_row(item, w, cx);
            if let Some(drag) = self.row_drags.get(&group) {
                let rows = self
                    .presented_groups()
                    .iter()
                    .find(|rows| rows.id() == group);
                drag.borrow_mut().set_order(
                    rows.into_iter()
                        .flat_map(|group| group.items())
                        .map(|item| item.id.to_string().into()),
                );
            }
            self.accept_page_cells(window.columns, window.status, w, cx);
        }
        true
    }

    pub(super) fn window_matches(&self, window: &TableWindow, limit: usize) -> bool {
        let Some(end) = window.offset.checked_add(limit) else {
            return false;
        };
        window.board_revision == self.read.revision()
            && window.view_revision == self.read.view_revision()
            && window.search_revision == self.read.search_revision()
            && window.items.len() == limit
            && self
                .row_windows
                .slots
                .get(window.offset..end)
                .is_some_and(|slots| slots.iter().all(Option::is_none))
            && window
                .items
                .iter()
                .all(|item| !self.row_windows.slots.contains(&Some(item.id)))
            && self.columns.accepted.as_ref().is_none_or(|columns| {
                window.columns.actor_id == columns.actor_id
                    && window.columns.board_revision == columns.board_revision
            })
    }

    pub(super) fn accept_row_window(
        &mut self,
        window: TableWindow,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = window.offset + window.items.len();
        let mut start = 0;
        let mut items = window.items.into_iter();
        // Loaded rows are already ordered. Insert only this slice, including
        // when a later page arrived first. Never clone all previous row titles.
        for group_index in 0..self.presented_groups().len() {
            let group = &self.presented_groups()[group_index];
            let stop = start + group.item_count();
            let first = start.max(window.offset);
            let last = stop.min(end);
            if first < last {
                let id = group.id().to_owned();
                let index = self.row_windows.slots[start..first]
                    .iter()
                    .flatten()
                    .count();
                let rows: Vec<_> = items.by_ref().take(last - first).collect();
                for (ordinal, item) in (first..last).zip(&rows) {
                    self.retain_name_row(item, w, cx);
                    self.row_windows.slots[ordinal] = Some(item.id);
                }
                if let Some(groups) = &mut self.presented_groups {
                    groups[group_index].insert_loaded_items(index, rows);
                } else {
                    self.read.insert_loaded_items(&id, index, rows);
                }
                if let Some(drag) = self.row_drags.get(&id) {
                    drag.borrow_mut().set_order(
                        self.presented_groups()[group_index]
                            .items()
                            .iter()
                            .map(|item| item.id.to_string().into()),
                    );
                }
            }
            start = stop;
            if start >= end {
                break;
            }
        }
        self.accept_page_cells(window.columns, window.status, w, cx);
    }

    /// Accept the cells of an arriving page or row. A matching column structure
    /// merges into the one index; only a changed definition takes the full path.
    fn accept_page_cells(
        &mut self,
        columns: ColumnTable,
        status: Option<StatusTable>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_merge_column_page(&columns) {
            self.merge_column_page(columns, w, cx);
            if let Some(status) = status {
                self.status.extend(status, cx);
            }
            cx.notify();
        } else {
            self.accept_window_cells(columns, status, w, cx);
        }
    }

    fn accept_window_cells(
        &mut self,
        mut columns: ColumnTable,
        status: Option<StatusTable>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(accepted) = self.columns.accepted.take() {
            let updated: HashMap<_, _> = columns
                .cells
                .iter()
                .enumerate()
                .map(|(index, cell)| ((cell.column_id, cell.item_id), index))
                .collect();
            for cell in accepted.cells {
                if let Some(&index) = updated.get(&(cell.column_id, cell.item_id)) {
                    if columns.cells[index].revision < cell.revision {
                        columns.cells[index] = cell;
                    }
                } else {
                    columns.cells.push(cell);
                }
            }
        }
        self.accept_columns(columns, w, cx);
        if let Some(status) = status {
            self.status.extend(status, cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn complete_window_in_test(
        &mut self,
        window: TableWindow,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_windows.invalidate();
        assert!(self.window_matches(&window, window.items.len()));
        self.accept_row_window(window, w, cx);
        cx.notify();
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use boardcraft_client::{CellValue, TypedCell};
    use gpui_kit::{ScrollDelta, TestAppContext, point, px, test::TestWindowExt};

    #[gpui_kit::test]
    fn row_request_planning_caps_deduplicates_and_prefetches_the_current_direction(
        cx: &mut TestAppContext,
    ) {
        let mut windows = RowWindows {
            slots: vec![None; 480],
            ..Default::default()
        };
        // Prefetch starts at the beginning of a page, rather than halfway through it.
        assert_eq!(windows.next_pages(Some((0, 10)), &[0], false), vec![0, 48]);
        assert_eq!(
            windows.next_pages(Some((96, 106)), &[96], true),
            vec![96, 48]
        );
        // Every missing visible page wins over speculative reads.
        assert_eq!(
            windows.next_pages(Some((40, 100)), &[0, 48, 96], false),
            vec![0, 48]
        );
        windows
            .requests
            .insert(0, cx.spawn(async |_| std::future::pending::<()>().await));
        assert_eq!(windows.next_pages(Some((0, 10)), &[0], false), vec![48]);
        windows
            .requests
            .insert(48, cx.spawn(async |_| std::future::pending::<()>().await));
        assert!(
            windows
                .next_pages(Some((432, 479)), &[432], false)
                .is_empty()
        );
        windows.requests.remove(&48);
        // A completion uses the latest viewport without retaining intermediate requests.
        assert_eq!(
            windows.next_pages(Some((432, 479)), &[432], false),
            vec![432]
        );
        windows.failed.insert(432);
        assert!(
            windows
                .next_pages(Some((432, 479)), &[432], false)
                .is_empty()
        );
        windows.retry();
        assert_eq!(
            windows.next_pages(Some((432, 479)), &[432], false),
            vec![432]
        );
        let generation = windows.generation;
        windows.invalidate();
        assert!(windows.requests.is_empty());
        assert_eq!(windows.generation, generation + 1);
    }

    #[gpui_kit::test]
    fn concurrent_row_pages_merge_out_of_order_and_invalidation_cancels_old_reads(
        cx: &mut TestAppContext,
    ) {
        let (handle, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let mut columns = super::super::columns::tests::number_snapshot(160);
        columns.cells.clear();
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a", "name":"Pages", "colour":"#443322", "revision":1, "collapsed":false, "item_count":96}
        ])).unwrap();
        let page = |offset| TableWindow {
            offset,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: (offset..offset + WINDOW_ROWS)
                .map(|ordinal| SavedItem {
                    group_id: None,
                    id: Uuid::from_u128(1000 + ordinal as u128),
                    title: format!("Row {ordinal}"),
                    revision: 1,
                    parent_item_id: None,
                    update_count: 0,
                })
                .collect(),
            columns: columns.clone(),
            status: None,
        };
        let first = page(0);
        let second = page(48);
        let (send_first, receive_first) = futures::channel::oneshot::channel();
        let (send_second, receive_second) = futures::channel::oneshot::channel();
        let (send_stale, receive_stale) = futures::channel::oneshot::channel();
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read =
                    MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
                table.set_column_structure(columns, None, w, cx);
                table.row_windows.invalidate();
                let first = cx.spawn(async move |_, _| receive_first.await.unwrap());
                let second = cx.spawn(async move |_, _| receive_second.await.unwrap());
                table.request_row_window(0, Some(first), w, cx);
                table.request_row_window(48, Some(second), w, cx);
                // A second observation cannot replace the active page or exceed the cap.
                table.request_row_window(48, None, w, cx);
                assert_eq!(table.row_windows.requests.len(), 2);
            });
        })
        .unwrap();
        assert!(send_second.send(Ok(second)).is_ok());
        cx.run_until_parked();
        cx.update(|cx| {
            let table = table.read(cx);
            assert_eq!(table.loaded_item(95), Some(Uuid::from_u128(1095)));
            assert_eq!(table.loaded_item(0), None);
            assert!(table.row_windows.requests.contains_key(&0));
            assert!(!table.row_windows.requests.contains_key(&48));
        });
        assert!(send_first.send(Ok(first)).is_ok());
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                assert_eq!(table.loaded_item(0), Some(Uuid::from_u128(1000)));
                assert_eq!(table.loaded_item(95), Some(Uuid::from_u128(1095)));
                assert!(table.row_windows.requests.is_empty());
                table.row_windows.slots[0] = None;
                let stale = cx.spawn(async move |_, _| receive_stale.await.unwrap());
                table.request_row_window(0, Some(stale), w, cx);
                table.row_windows.invalidate();
                assert!(table.row_windows.requests.is_empty());
            });
        })
        .unwrap();
        cx.run_until_parked();
        // The invalidated task's future is dropped; no old snapshot can be accepted.
        assert!(send_stale.send(Err(EditError::Conflict)).is_err());
    }

    #[gpui_kit::test]
    fn a_cold_scroll_prioritizes_the_latest_viewport_and_leaves_its_summary_available(
        cx: &mut TestAppContext,
    ) {
        let mut columns = super::super::columns::tests::number_snapshot(160);
        columns.board_revision = 7;
        columns.cells.clear();
        let column = columns
            .columns
            .iter()
            .find(|column| column.kind == ColumnKind::Number)
            .unwrap()
            .id;
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a", "name":"First", "colour":"#443322", "revision":1, "collapsed":false, "item_count":480},
            {"id":"g-b", "name":"Last", "colour":"#443322", "revision":1, "collapsed":false, "item_count":480,
             "summaries":[{"column_id":column, "label_id":null,"count":480,"start":null,"end":null,"value":"1234.50"}]}
        ])).unwrap();
        let destination = TableWindow {
            offset: 912,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: (912..960)
                .map(|id| SavedItem {
                    group_id: None,
                    id: Uuid::from_u128(id),
                    title: format!("Item {id}"),
                    revision: 1,
                    parent_item_id: None,
                    update_count: 0,
                })
                .collect(),
            columns: columns.clone(),
            status: None,
        };
        let binding = session::Session::with_item_audit_window_for_tests(destination);
        let (handle, table) =
            super::super::tests::visit_session_titles(cx, true, ["Ink", "Sketch"], binding);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read =
                    MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
                table.set_column_structure(columns, None, w, cx);
                table.row_windows.requests = [0, 48]
                    .into_iter()
                    .map(|page| {
                        (
                            page,
                            cx.spawn(async |_, _| std::future::pending::<()>().await),
                        )
                    })
                    .collect();
                table.row_windows.failed.insert(0);
                table.row_windows.visible_pages = vec![0];
                assert!(table.row_windows.load_failed());
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            w.scroll(
                "content-scroll",
                ScrollDelta::Pixels(point(px(0.), px(-4000.))),
                cx,
            );
            let bottom = table.read(cx).scroll.max_offset().y;
            w.scroll(
                "content-scroll",
                ScrollDelta::Pixels(point(px(0.), -bottom)),
                cx,
            );
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let windows = &table.read(cx).row_windows;
            assert_eq!(windows.requests.len(), MAX_ROW_REQUESTS);
            assert!(windows.requests.contains_key(&0));
            assert_eq!(windows.visible_pages, vec![912]);
            assert!(!windows.load_failed());
            assert_eq!(
                w.find(format!("number-total-g-b-{column}")).label(),
                Some("1234.50")
            );
            assert!(w.find(format!("row-{}", Uuid::from_u128(959))).visible());

            table.update(cx, |table, cx| {
                table.row_windows.requests.remove(&48);
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let table = table.read(cx);
            assert_eq!(table.loaded_item(959), Some(Uuid::from_u128(959)));
            // Only the destination is served. The intermediate jump can fail
            // without replacing the destination or surfacing its retry banner.
            assert!(table.row_windows.failed.contains(&0));
            assert!(!table.row_windows.load_failed());
        });
    }

    #[gpui_kit::test]
    fn sparse_row_pages_keep_hidden_definitions_and_an_open_visible_draft(cx: &mut TestAppContext) {
        let (handle, table, first, second, column) = mount_structure_pages(cx);
        let hidden = Uuid::from_u128(502);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                let mut structure = table.columns.accepted.as_ref().unwrap().clone();
                let mut definition = structure.columns[1].clone();
                definition.id = hidden;
                definition.title = "Hidden inputs".into();
                definition.position += 1;
                structure.columns.push(definition);
                table.set_column_structure(structure, None, w, cx);
                let mut settings = boardcraft_client::ViewSettings::default();
                settings.hidden_column_ids.push(hidden.to_string());
                table.sync_table_presentation(&settings);
                table.complete_window_in_test(page_window(table, 0, first, "Ink", "1.25"), w, cx);
                assert!(table.accepted_value(hidden, first).is_none());
            });
            w.render_frame(cx);
            w.click(format!("text-cell-{column}-{first}"), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            w.press("secondary-a", cx);
            w.input("12.75", cx);
            table.update(cx, |table, cx| {
                table.complete_window_in_test(page_window(table, 1, second, "Sketch", "20"), w, cx);
                let accepted = table.columns.accepted.as_ref().unwrap();
                assert_eq!(accepted.columns.len(), 3);
                assert_eq!(accepted.cells.len(), 2);
                assert!(accepted.cells.iter().all(|cell| cell.column_id == column));
                assert!(table.accepted_value(hidden, second).is_none());
                assert_eq!(
                    table
                        .accepted_value(column, second)
                        .unwrap()
                        .value
                        .content(),
                    Some("20")
                );
            });
            w.render_frame(cx);
            assert_eq!(
                w.find(format!("text-input-{column}-{first}")).value(),
                Some("12.75")
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_mounted_structure_merges_its_first_page_into_one_index(cx: &mut TestAppContext) {
        let structure = mount_structure_pages(cx);
        let (handle, table, first, second, column) = structure;
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.columns.menu = Some(("g-a".into(), column));
                table.complete_window_in_test(page_window(table, 0, first, "Ink", "1.25"), w, cx);
                assert_eq!(table.columns.menu, Some(("g-a".into(), column)));
                assert_eq!(
                    table.accepted_value(column, first).unwrap().value.content(),
                    Some("1.25")
                );
                table.complete_window_in_test(page_window(table, 1, second, "Sketch", "20"), w, cx);
                assert_eq!(table.columns.menu, Some(("g-a".into(), column)));
                assert_eq!(
                    table.accepted_value(column, first).unwrap().value.content(),
                    Some("1.25")
                );
                assert_eq!(
                    table
                        .accepted_value(column, second)
                        .unwrap()
                        .value
                        .content(),
                    Some("20")
                );
                assert_eq!(table.columns.accepted.as_ref().unwrap().cells.len(), 2);
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn remounting_a_structure_rebuilds_the_one_page_index_without_dropping_cells(
        cx: &mut TestAppContext,
    ) {
        let (handle, table, first, second, column) = mount_structure_pages(cx);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.complete_window_in_test(page_window(table, 0, first, "Ink", "1.25"), w, cx);
                assert_eq!(table.columns.accepted.as_ref().unwrap().cells.len(), 1);
                // Switching back to Main supplies the definitions without cells.
                let structure = table.columns.accepted.as_ref().unwrap().clone();
                let structure = ColumnTable {
                    cells: Vec::new(),
                    ..structure
                };
                table.set_column_structure(structure, None, w, cx);
                assert!(table.columns.accepted.as_ref().unwrap().cells.is_empty());
                table.complete_window_in_test(page_window(table, 1, second, "Sketch", "20"), w, cx);
                assert_eq!(table.columns.accepted.as_ref().unwrap().cells.len(), 1);
                assert!(table.accepted_value(column, first).is_none());
                assert_eq!(
                    table
                        .accepted_value(column, second)
                        .unwrap()
                        .value
                        .content(),
                    Some("20")
                );
            });
        })
        .unwrap();
    }

    fn mount_structure_pages(
        cx: &mut TestAppContext,
    ) -> (gpui_kit::AnyWindowHandle, Entity<Table>, Uuid, Uuid, Uuid) {
        let (handle, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let [first, second] = [59, 61].map(Uuid::from_u128);
        let mut structure = super::super::columns::tests::number_snapshot(160);
        structure.cells.clear();
        let column = structure.columns[1].id;
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a", "name":"First", "colour":"#443322", "revision":1, "collapsed":false, "item_count":1},
            {"id":"g-b", "name":"Last", "colour":"#443322", "revision":1, "collapsed":false, "item_count":1}
        ]))
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read =
                    MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
                table.set_column_structure(structure, None, w, cx);
                assert!(table.columns.accepted.as_ref().unwrap().cells.is_empty());
            });
        })
        .unwrap();
        (handle, table, first, second, column)
    }

    fn page_window(
        table: &Table,
        offset: usize,
        id: Uuid,
        title: &str,
        number: &str,
    ) -> TableWindow {
        let mut columns = table.columns.accepted.as_ref().unwrap().clone();
        columns.cells.clear();
        columns.cells.push(TypedCell {
            column_id: columns.columns[1].id,
            item_id: id,
            revision: 1,
            value: CellValue::Number(Some(number.into())),
        });
        TableWindow {
            offset,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: vec![SavedItem {
                group_id: None,
                id,
                title: title.into(),
                revision: 1,
                parent_item_id: None,
                update_count: 0,
            }],
            columns,
            status: None,
        }
    }

    #[gpui_kit::test]
    fn jumping_to_a_near_limit_groups_footer_requests_only_its_visible_page(
        cx: &mut TestAppContext,
    ) {
        let mut columns = super::super::columns::tests::number_snapshot(160);
        columns.board_revision = 7;
        columns.cells.clear();
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a", "name":"Done", "colour":"#443322", "revision":1, "collapsed":false, "item_count":99959},
            {"id":"g-b", "name":"Empty", "colour":"#443322", "revision":1, "collapsed":false, "item_count":0}
        ]))
        .unwrap();
        let destination = TableWindow {
            offset: 99936,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: (99936..99959)
                .map(|id| SavedItem {
                    group_id: None,
                    id: Uuid::from_u128(id),
                    title: format!("Item {id}"),
                    revision: 1,
                    parent_item_id: None,
                    update_count: 0,
                })
                .collect(),
            columns: columns.clone(),
            status: None,
        };
        let binding = session::Session::with_item_audit_window_for_tests(destination);
        let (handle, table) =
            super::super::tests::visit_session_titles(cx, true, ["Ink", "Sketch"], binding);
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read =
                    MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
                table.set_column_structure(columns, None, w, cx);
                // Keep both ordinary reads busy while the jump uses reserved capacity.
                table.row_windows.requests = [0, 48]
                    .into_iter()
                    .map(|page| {
                        (
                            page,
                            cx.spawn(async |_, _| std::future::pending::<()>().await),
                        )
                    })
                    .collect();
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.update_window(handle, |_, w, cx| {
            let bottom = table.read(cx).scroll.max_offset().y;
            w.scroll(
                "content-scroll",
                ScrollDelta::Pixels(point(px(0.), -bottom)),
                cx,
            );
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            let windows = &table.read(cx).row_windows;
            assert_eq!(windows.visible_pages, vec![99936]);
            table.update(cx, |table, cx| {
                table.row_windows.requests.remove(&48);
                cx.notify();
            });
            w.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let table = table.read(cx);
            assert_eq!(table.loaded_item(99958), Some(Uuid::from_u128(99958)));
            assert!(table.row_windows.slots[..99936].iter().all(Option::is_none));
            assert!(table.row_windows.failed.is_empty());
            assert_eq!(table.row_windows.requests.len(), 1);
            assert!(table.row_windows.requests.contains_key(&0));
        });
    }

    #[gpui_kit::test]
    fn accepting_a_row_page_keeps_the_other_page_and_open_column_menu(cx: &mut TestAppContext) {
        let (handle, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let [first, second] = [59, 61].map(Uuid::from_u128);
        let column = Uuid::from_u128(501);
        let mut structure = super::super::columns::tests::number_snapshot(160);
        structure.cells.clear();
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a", "name":"First", "colour":"#443322", "revision":1, "collapsed":false, "item_count":48},
            {"id":"g-b", "name":"Last", "colour":"#443322", "revision":1, "collapsed":false, "item_count":1}
        ])).unwrap();
        let page = |offset, id, title: &str, number: &str| {
            let mut columns = structure.clone();
            columns.cells.push(TypedCell {
                column_id: column,
                item_id: id,
                revision: 1,
                value: CellValue::Number(Some(number.into())),
            });
            TableWindow {
                offset,
                board_revision: 7,
                view_revision: 1,
                search_revision: None,
                items: vec![SavedItem {
                    group_id: None,
                    id,
                    title: title.into(),
                    revision: 1,
                    parent_item_id: None,
                    update_count: 0,
                }],
                columns,
                status: None,
            }
        };
        let (first_page, second_page) = (
            page(0, first, "Ink", "1.25"),
            page(48, second, "Sketch", "20"),
        );
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read =
                    MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
                table.set_column_structure(structure, None, w, cx);
                table.complete_window_in_test(first_page, w, cx);
                let old_row = table.rows[&first].entity_id();
                table.columns.menu = Some(("g-a".into(), column));
                table.complete_window_in_test(second_page, w, cx);
                assert_eq!(table.rows[&first].entity_id(), old_row);
                assert_eq!(
                    table.accepted_value(column, first).unwrap().value.content(),
                    Some("1.25")
                );
                assert_eq!(
                    table
                        .accepted_value(column, second)
                        .unwrap()
                        .value
                        .content(),
                    Some("20")
                );
                assert_eq!(table.columns.menu, Some(("g-a".into(), column)));
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn save_moves_only_the_matching_row_between_loaded_groups(cx: &mut TestAppContext) {
        let (handle, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let [sibling, moved, middle, last] = [59, 61, 62, 63].map(Uuid::from_u128);
        let layout = |counts: [usize; 2]| {
            let groups = ["g-a", "g-b"].into_iter().zip(counts).map(|(id, count)| {
                serde_json::json!({
                    "id": id, "name": "Work", "colour": "#443322", "revision": 1,
                    "collapsed": false, "items": [], "item_count": count,
                })
            });
            MainTableRead::from_structure_response(
                serde_json::from_value(serde_json::Value::Array(groups.collect())).unwrap(),
                7,
                1,
                true,
                true,
            )
            .unwrap()
        };
        let rows = [
            (sibling, "Ink"),
            (moved, "Sketch"),
            (middle, "Paint"),
            (last, "Clay"),
        ]
        .map(|(id, title)| SavedItem {
            group_id: None,
            parent_item_id: None,
            id,
            title: title.into(),
            revision: 1,
            update_count: 0,
        });
        let columns = super::super::columns::tests::snapshot(160);
        let initial = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: rows.to_vec(),
            columns: columns.clone(),
            status: None,
        };
        let moved_window = |offset, revision| TableWindow {
            offset,
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                revision,
                ..rows[1].clone()
            }],
            ..initial.clone()
        };
        cx.update_window(handle, |_, w, cx| {
            table.update(cx, |table, cx| {
                table.read = layout([2, 2]);
                table.set_column_structure(columns, None, w, cx);
                table.complete_window_in_test(initial.clone(), w, cx);
                table
                    .selection_groups
                    .insert("g-a".into(), HashSet::from([sibling, moved]));
                table
                    .selection_groups
                    .insert("g-b".into(), HashSet::from([middle, last]));
            });
            w.render_frame(cx);
            w.click(format!("check-{sibling}"), cx);
            w.click("add-input-g-a", cx);
            w.input("Unsent title", cx);
            table.update(cx, |table, cx| {
                let generation = table.row_windows.generation;
                let entities = [sibling, moved, middle, last].map(|id| table.rows[&id].entity_id());
                assert!(table.accept_changed_row(
                    moved,
                    2,
                    layout([1, 3]),
                    moved_window(1, 2),
                    w,
                    cx
                ));
                assert_eq!(
                    table.row_windows.slots,
                    [sibling, moved, middle, last].map(Some)
                );
                assert_eq!(table.presented_groups()[1].items()[0].id, moved);
                assert_eq!(table.selection_groups["g-a"], HashSet::from([sibling]));
                assert_eq!(
                    table.selection_groups["g-b"],
                    HashSet::from([moved, middle, last])
                );

                assert!(!table.accept_changed_row(
                    moved,
                    2,
                    layout([2, 2]),
                    moved_window(0, 1),
                    w,
                    cx
                ));
                assert!(table.accept_changed_row(
                    moved,
                    3,
                    layout([2, 2]),
                    moved_window(0, 3),
                    w,
                    cx
                ));
                assert_eq!(
                    table.row_windows.slots,
                    [moved, sibling, middle, last].map(Some)
                );
                assert_eq!(table.presented_groups()[0].items()[0].id, moved);
                assert_eq!(table.presented_groups()[0].items()[0].revision, 3);
                assert_eq!(table.row_windows.generation, generation + 2);
                assert_eq!(table.selection, [sibling]);
                assert_eq!(
                    [sibling, moved, middle, last].map(|id| table.rows[&id].entity_id()),
                    entities
                );
            });
            w.render_frame(cx);
            assert_eq!(w.find("add-input-g-a").value(), Some("Unsent title"));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn import_update_refreshes_one_row_and_keeps_other_edits(cx: &mut TestAppContext) {
        let (handle, table) = super::super::tests::visit_titles(cx, true, ["Ink", "Sketch"]);
        let [sibling, item, notes] = [59, 61, 501].map(Uuid::from_u128);
        let groups = serde_json::from_value(serde_json::json!([
            {"id":"g-a","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1},
            {"id":"g-b","name":"Work","colour":"#443322","revision":1,"collapsed":false,"items":[],"item_count":1}
        ]))
        .unwrap();
        let layout = MainTableRead::from_structure_response(groups, 7, 1, true, true).unwrap();
        let columns = super::super::columns::tests::snapshot(160);
        let rows = [(sibling, "Ink"), (item, "Sketch")].map(|(id, title)| SavedItem {
            group_id: None,
            parent_item_id: None,
            id,
            title: title.into(),
            revision: 1,
            update_count: 0,
        });
        let initial = TableWindow {
            offset: 0,
            board_revision: 7,
            view_revision: 1,
            search_revision: None,
            items: rows.to_vec(),
            columns: columns.clone(),
            status: None,
        };
        let imported = TypedCell {
            column_id: notes,
            item_id: item,
            revision: 2,
            value: CellValue::Text(Some("Imported notes".into())),
        };
        let update = TableWindow {
            offset: 1,
            items: vec![SavedItem {
                group_id: None,
                parent_item_id: None,
                revision: 2,
                ..rows[1].clone()
            }],
            columns: ColumnTable {
                cells: vec![imported.clone()],
                ..columns.clone()
            },
            ..initial.clone()
        };
        let sibling_entity = cx
            .update_window(handle, |_, w, cx| {
                table.update(cx, |table, cx| {
                    table.read = layout.clone();
                    table.binding = session::Session::with_search_window_for_tests(
                        "",
                        layout,
                        update.columns.clone(),
                        update,
                    );
                    table.set_column_structure(
                        ColumnTable {
                            cells: Vec::new(),
                            ..columns
                        },
                        None,
                        w,
                        cx,
                    );
                    table.complete_window_in_test(initial, w, cx);
                });
                w.render_frame(cx);
                w.click(format!("check-{sibling}"), cx);
                w.click("add-input-g-a", cx);
                w.input("Unsent title", cx);
                let entity = table.read(cx).rows[&sibling].entity_id();
                table.update(cx, |table, cx| table.refresh_imported_item(item, w, cx));
                entity
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, w, cx| {
            w.render_frame(cx);
            let table = table.read(cx);
            assert_eq!(table.accepted_value(notes, item), Some(&imported));
            assert_eq!(table.rows[&sibling].entity_id(), sibling_entity);
            assert_eq!(table.selection, [sibling]);
            assert_eq!(table.loaded_item(1), Some(item));
            assert_eq!(w.find("add-input-g-a").value(), Some("Unsent title"));
            assert!(!table.reconcile);
        })
        .unwrap();
    }
}
