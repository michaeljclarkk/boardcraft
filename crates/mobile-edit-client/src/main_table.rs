use super::{columns::valid_date_value, *};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

impl ViewFilters {
    pub fn main_table_query(&self, search: &str) -> String {
        let mut query = format!("search={}", crate::encode_query(search));
        if *self != Self::default() {
            let filters = serde_json::to_string(self).expect("ViewFilters is JSON serializable");
            query.push_str("&filters=");
            query.push_str(&crate::encode_query(&filters));
        }
        query
    }
}

/// Complete authorized snapshot, independent of whether a body is folded.
#[derive(Clone)]
pub struct MainTableRead {
    groups: Vec<MainTableGroup>,
    revision: i64,
    view_revision: i64,
    search_revision: Option<Uuid>,
    editable: bool,
    manageable: bool,
    name_only: bool,
    structure: bool,
    saved_view: Option<SavedView>,
    view_groups: Vec<TableViewGroup>,
    issues: Vec<String>,
    column_summaries: Vec<GroupColumnSummary>,
    preview_titles: Arc<[String]>,
    preview_parents: Arc<HashMap<usize, Uuid>>,
}

#[derive(Deserialize)]
struct PreviewParent {
    ordinal: usize,
    parent: Uuid,
}

/// Canonical structure wire response, normalized into the existing table cache.
#[derive(Deserialize)]
pub struct TableStructure {
    #[serde(default)]
    preview_titles: Vec<String>,
    #[serde(default)]
    preview_parents: Vec<PreviewParent>,
    pub groups: Vec<MainTableGroup>,
    pub saved_view: SavedView,
    pub view_groups: Vec<TableViewGroup>,
    pub issues: Vec<String>,
    pub column_summaries: Vec<GroupColumnSummary>,
}
impl TableStructure {
    pub fn checked(
        self,
        board: Uuid,
        query: &TableViewQuery,
        meta: crate::gql::Meta,
    ) -> Result<MainTableRead, EditError> {
        if self.saved_view.board_id != board
            || self.saved_view.id.is_nil()
            || query.view_id.is_some_and(|view| view != self.saved_view.id)
            || self.saved_view.revision < 1
            || meta
                .search_revision
                .is_none_or(|revision| revision.is_nil())
            || meta.view_revision != Some(self.saved_view.revision)
        {
            return Err(EditError::Transport);
        }
        let mut ids = HashSet::new();
        if self.view_groups.iter().any(|group| {
            group.id.trim().is_empty()
                || !ids.insert(&group.id)
                || group.total_count.saturating_add(group.subitem_count)
                    > MainTableRead::MAX_WINDOWED_ROWS
                || group.source_group_id.as_ref().is_some_and(|source| {
                    !self.groups.iter().any(|physical| physical.id() == source)
                })
        }) {
            return Err(EditError::Transport);
        }
        if self.column_summaries.iter().any(|summary| {
            summary.column_id.is_nil()
                || summary
                    .group_id
                    .as_ref()
                    .is_none_or(|group| group != "$all" && !ids.contains(group))
        }) {
            return Err(EditError::Transport);
        }
        let count = self
            .view_groups
            .iter()
            .try_fold(0usize, |total, group| {
                total.checked_add(group.total_count + group.subitem_count)
            })
            .ok_or(EditError::Transport)?;
        if count > MainTableRead::MAX_WINDOWED_ROWS || self.preview_titles.len() > count {
            return Err(EditError::Transport);
        }
        let mut parents = HashMap::with_capacity(self.preview_parents.len());
        for PreviewParent { ordinal, parent } in self.preview_parents {
            if ordinal >= count || parent.is_nil() || parents.insert(ordinal, parent).is_some() {
                return Err(EditError::Transport);
            }
        }
        let mut read = MainTableRead::from_structure_response(
            self.groups,
            meta.board_revision()?,
            self.saved_view.revision,
            meta.editable,
            meta.manageable,
        )?
        .with_search_revision(meta.search_revision);
        read.saved_view = Some(self.saved_view);
        read.view_groups = self.view_groups;
        read.issues = self.issues;
        read.column_summaries = self.column_summaries;
        read.preview_titles = self.preview_titles.into();
        read.preview_parents = Arc::new(parents);
        Ok(read)
    }
}

impl MainTableRead {
    // The UI reserves a slot for every row in a structure response.
    pub const MAX_WINDOWED_ROWS: usize = 100_000;

    /// Validate a transport-neutral snapshot before it reaches a view.
    pub fn from_response(
        groups: Vec<MainTableGroup>,
        revision: i64,
        view_revision: i64,
        editable: bool,
        manageable: bool,
    ) -> Result<Self, EditError> {
        Self::validate(groups, revision, view_revision, editable, manageable, false)
    }

    fn validate(
        groups: Vec<MainTableGroup>,
        revision: i64,
        view_revision: i64,
        editable: bool,
        manageable: bool,
        structure: bool,
    ) -> Result<Self, EditError> {
        let row_limit = if structure {
            Self::MAX_WINDOWED_ROWS
        } else {
            500
        };
        let mut ids = HashSet::new();
        let mut items = HashSet::new();
        if revision < 1
            || view_revision < 1
            || groups.len() > 500
            || groups
                .iter()
                .map(|g| g.item_count().clamp(1, row_limit + 1))
                .sum::<usize>()
                > row_limit
            || groups.iter().any(|g| {
                g.id.trim().is_empty()
                    || g.revision < 1
                    || !g
                        .colour
                        .strip_prefix('#')
                        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    || !ids.insert(&g.id)
                    || g.items.len() > g.item_count()
                    || g.summaries.iter().flatten().any(|summary| {
                        summary.column_id.is_nil()
                            || [summary.start.as_ref(), summary.end.as_ref()]
                                .into_iter()
                                .flatten()
                                .any(|date| !valid_date_value(&DateValue::new(date.clone(), None)))
                            || summary
                                .start
                                .as_ref()
                                .zip(summary.end.as_ref())
                                .is_some_and(|(start, end)| start > end)
                    })
                    || g.items
                        .iter()
                        .any(|r| r.id.is_nil() || r.revision < 1 || !items.insert(r.id))
            })
        {
            return Err(EditError::Transport);
        }
        Ok(Self {
            groups,
            revision,
            view_revision,
            search_revision: None,
            editable,
            manageable,
            name_only: false,
            structure,
            saved_view: None,
            view_groups: Vec::new(),
            issues: Vec::new(),
            column_summaries: Vec::new(),
            preview_titles: Arc::default(),
            preview_parents: Arc::default(),
        })
    }

    pub fn from_structure_response(
        groups: Vec<MainTableGroup>,
        revision: i64,
        view_revision: i64,
        editable: bool,
        manageable: bool,
    ) -> Result<Self, EditError> {
        if groups
            .iter()
            .any(|group| group.item_count.is_none() || !group.items.is_empty())
        {
            return Err(EditError::Transport);
        }
        Self::validate(groups, revision, view_revision, editable, manageable, true)
    }

    /// Adapt a scoped host's authorized name rows to the shared board surface.
    pub fn from_flat_response(rows: Vec<SavedItem>, editable: bool) -> Result<Self, EditError> {
        let groups = serde_json::from_value(serde_json::json!([{
            "id": "main", "name": "Items", "colour": "#579bfc", "revision": 1,
            "collapsed": false, "items": rows
        }]))
        .map_err(|_| EditError::Transport)?;
        let mut read = Self::from_response(groups, 1, 1, editable, false)?;
        read.name_only = true;
        Ok(read)
    }

    pub fn is_name_only(&self) -> bool {
        self.name_only
    }
    pub fn is_structure(&self) -> bool {
        self.structure
    }
    pub fn groups(&self) -> &[MainTableGroup] {
        &self.groups
    }
    pub fn saved_view(&self) -> Option<&SavedView> {
        self.saved_view.as_ref()
    }
    /// These labels and tree positions belong only to the current projection.
    /// Edits and selections must wait for an authoritative window.
    pub fn preview_title(&self, ordinal: usize) -> Option<&str> {
        self.preview_titles.get(ordinal).map(String::as_str)
    }
    pub fn preview_parent(&self, ordinal: usize) -> Option<Uuid> {
        self.preview_parents.get(&ordinal).copied()
    }
    pub fn with_view_definition(
        mut self,
        saved_view: SavedView,
        view_groups: Vec<TableViewGroup>,
        issues: Vec<String>,
        column_summaries: Vec<GroupColumnSummary>,
        fingerprint: Uuid,
    ) -> Self {
        self.view_revision = saved_view.revision;
        self.saved_view = Some(saved_view);
        self.view_groups = view_groups;
        self.issues = issues;
        self.column_summaries = column_summaries;
        self.with_search_revision(Some(fingerprint))
    }
    pub fn view_groups(&self) -> &[TableViewGroup] {
        &self.view_groups
    }
    pub fn issues(&self) -> &[String] {
        &self.issues
    }
    pub fn column_summaries(&self) -> &[GroupColumnSummary] {
        &self.column_summaries
    }
    /// Refresh aggregates for the same projection without replacing any loaded rows.
    pub fn replace_summaries(&mut self, from: &Self) -> bool {
        if !self.is_structure()
            || !from.is_structure()
            || self.revision != from.revision
            || self.search_revision != from.search_revision
            || !self.same_layout(from, &[])
            || self
                .groups
                .iter()
                .zip(&from.groups)
                .any(|(current, incoming)| current.subitem_count != incoming.subitem_count)
        {
            return false;
        }
        self.adopt_summaries(from);
        true
    }

    fn adopt_summaries(&mut self, from: &Self) {
        self.preview_titles.clone_from(&from.preview_titles);
        self.preview_parents.clone_from(&from.preview_parents);
        self.column_summaries.clone_from(&from.column_summaries);
        self.view_groups.clone_from(&from.view_groups);
        for (current, incoming) in self.groups.iter_mut().zip(&from.groups) {
            if incoming.summaries.is_some() {
                current.summaries.clone_from(&incoming.summaries);
            }
        }
    }
    pub fn insert_loaded_items(&mut self, group: &str, index: usize, items: Vec<SavedItem>) {
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == group) {
            group.insert_loaded_items(index, items);
        }
    }
    /// Replace the loaded rows in physical order. The group's extent is independent of loading.
    pub fn replace_loaded_items(&mut self, group: &str, items: Vec<SavedItem>) {
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == group) {
            debug_assert!(items.len() <= group.item_count());
            group.items = items;
        }
    }
    /// Adopt a verified append without discarding the rows already loaded by this view.
    pub fn accept_item_append(
        &mut self,
        next: &Self,
        appended: Option<(&str, &SavedItem)>,
    ) -> bool {
        if self.revision != next.revision
            || !self.same_layout(next, appended.map(|(group, _)| (group, 1)).as_slice())
        {
            return false;
        }
        if let Some((group, item)) = appended {
            if self
                .groups
                .iter()
                .any(|group| group.items.iter().any(|row| row.id == item.id))
            {
                return false;
            }
            let Some(group) = self.groups.iter_mut().find(|current| current.id == group) else {
                return false;
            };
            if let Some(count) = &mut group.item_count {
                *count += 1;
            }
            group.items.push(item.clone());
        } else if self.search_revision != next.search_revision {
            return false;
        }
        self.search_revision = next.search_revision;
        self.adopt_summaries(next);
        true
    }

    pub fn accept_item_reorder(&mut self, next: &Self) -> bool {
        if self.revision.checked_add(1) != Some(next.revision)
            || self.search_revision.is_some()
            || next.search_revision.is_some()
            || !self.same_layout(next, &[])
        {
            return false;
        }
        self.revision = next.revision;
        self.adopt_summaries(next);
        true
    }

    /// A confirmed Status label edit advances board metadata without changing its rows or layout.
    pub fn accept_status_label_revisions(&mut self, revisions: &StatusLabelRevisions) -> bool {
        if !revisions.is_valid() || self.revision != revisions.previous_board_revision {
            return false;
        }
        self.revision = revisions.board_revision;
        true
    }

    /// Refresh a changed item's search version while its surrounding layout is still valid.
    pub fn accept_item_update(&mut self, next: &Self) -> bool {
        if self.revision != next.revision
            || self.search_revision.is_some() != next.search_revision.is_some()
            || !self.same_layout(next, &[])
        {
            return false;
        }
        self.search_revision = next.search_revision;
        self.adopt_summaries(next);
        true
    }

    /// Keep projected rows already loaded when a confirmed write makes one item leave the view.
    pub fn accept_projected_item_removal(&mut self, next: &Self, group: &str, item: Uuid) -> bool {
        if !self.is_structure()
            || self.revision != next.revision
            || self.search_revision.is_none()
            || next.search_revision.is_none()
            || self.search_revision == next.search_revision
            || !self.same_layout(next, &[(group, -1)])
        {
            return false;
        }
        let Some(group) = self.groups.iter_mut().find(|current| current.id == group) else {
            return false;
        };
        let Some(index) = group.items.iter().position(|row| row.id == item) else {
            return false;
        };
        let Some(count) = &mut group.item_count else {
            return false;
        };
        *count -= 1;
        group.items.remove(index);
        self.search_revision = next.search_revision;
        self.adopt_summaries(next);
        true
    }

    /// Adopt the two group counts after the saved row is found at its new position.
    pub fn accept_projected_item_move(
        &mut self,
        next: &Self,
        source: &str,
        destination: &str,
        item: &SavedItem,
    ) -> bool {
        if !self.is_structure()
            || !next.is_structure()
            || self.revision != next.revision
            || self.search_revision.is_some() != next.search_revision.is_some()
            || source == destination
            || !self.same_layout(next, &[(source, -1), (destination, 1)])
        {
            return false;
        }
        let Some(source) = self.groups.iter().position(|group| group.id == source) else {
            return false;
        };
        let Some(destination) = self.groups.iter().position(|group| group.id == destination) else {
            return false;
        };
        let Some(index) = self.groups[source]
            .items
            .iter()
            .position(|current| current.id == item.id && current.revision <= item.revision)
        else {
            return false;
        };
        self.groups[source].item_count = next.groups[source].item_count;
        self.groups[source].items.remove(index);
        self.groups[destination].item_count = next.groups[destination].item_count;
        self.groups[destination].items.push(item.clone());
        self.search_revision = next.search_revision;
        self.adopt_summaries(next);
        true
    }

    fn same_layout(&self, next: &Self, changed_counts: &[(&str, isize)]) -> bool {
        self.view_revision == next.view_revision
            && self.editable == next.editable
            && self.manageable == next.manageable
            && self.groups.len() == next.groups.len()
            && self.groups.iter().zip(&next.groups).all(|(before, after)| {
                before.id == after.id
                    && before.name == after.name
                    && before.colour == after.colour
                    && before.revision == after.revision
                    && before.collapsed == after.collapsed
                    && before.item_count().checked_add_signed(
                        changed_counts
                            .iter()
                            .find_map(|(id, delta)| (*id == before.id).then_some(*delta))
                            .unwrap_or(0),
                    ) == Some(after.item_count())
            })
    }
    /// Accept only a newer name for an existing row. A realtime name event must
    /// not replace group/view state or reset unrelated drafts in the client.
    pub fn accept_item_name(&mut self, saved: &SavedItem) -> bool {
        let Some(current) = self
            .groups
            .iter_mut()
            .flat_map(|group| &mut group.items)
            .find(|item| item.id == saved.id)
        else {
            return false;
        };
        if saved.revision <= current.revision {
            return false;
        }
        *current = saved.clone();
        true
    }
    /// Visual reports carry the same board concurrency token as table reads.
    pub fn accept_visual_report_revision(&mut self, revision: i64) {
        if revision > self.revision {
            self.revision = revision;
        }
    }

    pub fn revision(&self) -> i64 {
        self.revision
    }
    pub fn view_revision(&self) -> i64 {
        self.view_revision
    }
    pub fn search_revision(&self) -> Option<Uuid> {
        self.search_revision
    }
    pub fn with_search_revision(mut self, search_revision: Option<Uuid>) -> Self {
        if self.search_revision != search_revision {
            self.preview_titles = Arc::default();
            self.preview_parents = Arc::default();
        }
        self.search_revision = search_revision;
        self
    }
    pub fn is_editable(&self) -> bool {
        self.editable
    }
    pub fn is_manageable(&self) -> bool {
        self.manageable
    }
}

/// Top-level items currently selectable in one Main table group, in display order.
#[derive(Clone, Debug, Deserialize)]
pub struct GroupSelection {
    pub group_id: String,
    pub board_revision: i64,
    pub view_revision: i64,
    pub search_revision: Option<Uuid>,
    pub items: Vec<SavedItem>,
}

impl GroupSelection {
    pub const MAX_ITEMS: usize = 10_000;

    pub fn checked(self, group: &str, search: &str) -> Result<Self, EditError> {
        self.checked_projection(group, !search.trim().is_empty())
    }
    pub fn checked_view(self, group: &str) -> Result<Self, EditError> {
        if self.items.iter().any(|item| {
            item.group_id
                .as_ref()
                .is_none_or(|group| group.trim().is_empty())
        }) {
            return Err(EditError::Transport);
        }
        self.checked_projection(group, true)
    }
    fn checked_projection(self, group: &str, projected: bool) -> Result<Self, EditError> {
        let mut ids = HashSet::with_capacity(self.items.len().min(Self::MAX_ITEMS));
        if self.group_id != group
            || self.group_id.trim().is_empty()
            || self.board_revision < 1
            || self.view_revision < 1
            || self.search_revision.is_some() != projected
            || self
                .search_revision
                .is_some_and(|revision| revision.is_nil())
            || self.items.len() > Self::MAX_ITEMS
            || self
                .items
                .iter()
                .any(|item| item.id.is_nil() || item.revision < 1 || !ids.insert(item.id))
        {
            return Err(EditError::Transport);
        }
        Ok(self)
    }
}

/// An inclusive Main table selection, always in display order.
#[derive(Clone, Debug, Deserialize)]
pub struct RangeSelection {
    pub anchor_id: Uuid,
    pub target_id: Uuid,
    pub board_revision: i64,
    pub view_revision: i64,
    pub search_revision: Option<Uuid>,
    pub items: Vec<SavedItem>,
    #[serde(default)]
    pub groups: Vec<RangeSelectionGroup>,
}

/// Complete matching root membership for a group touched by a range.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RangeSelectionGroup {
    pub group_id: String,
    pub item_ids: Vec<Uuid>,
}

impl RangeSelection {
    pub const MAX_ITEMS: usize = GroupSelection::MAX_ITEMS;

    pub fn checked(self, anchor: Uuid, target: Uuid, search: &str) -> Result<Self, EditError> {
        self.checked_projection(anchor, target, !search.trim().is_empty())
    }
    pub fn checked_view(self, anchor: Uuid, target: Uuid) -> Result<Self, EditError> {
        if self.items.iter().any(|item| {
            item.group_id
                .as_ref()
                .is_none_or(|group| group.trim().is_empty())
        }) {
            return Err(EditError::Transport);
        }
        self.checked_projection(anchor, target, true)
    }
    fn checked_projection(
        self,
        anchor: Uuid,
        target: Uuid,
        projected: bool,
    ) -> Result<Self, EditError> {
        let endpoints = self.items.first().zip(self.items.last());
        let mut ids = HashSet::with_capacity(self.items.len().min(Self::MAX_ITEMS));
        if self.anchor_id != anchor
            || self.target_id != target
            || self.board_revision < 1
            || self.view_revision < 1
            || self.search_revision.is_some() != projected
            || self
                .search_revision
                .is_some_and(|revision| revision.is_nil())
            || self.items.len() > Self::MAX_ITEMS
            || !endpoints.is_some_and(|(first, last)| {
                (first.id, last.id) == (anchor, target) || (first.id, last.id) == (target, anchor)
            })
            || self
                .items
                .iter()
                .any(|item| item.id.is_nil() || item.revision < 1 || !ids.insert(item.id))
        {
            return Err(EditError::Transport);
        }
        if !self.groups.is_empty() {
            let mut groups = HashSet::new();
            let mut members = HashSet::new();
            for group in &self.groups {
                if group.group_id.trim().is_empty()
                    || !groups.insert(group.group_id.as_str())
                    || group.item_ids.len() > Self::MAX_ITEMS
                    || members.len() + group.item_ids.len() > 3 * Self::MAX_ITEMS
                {
                    return Err(EditError::Transport);
                }
                let mut intersects_range = false;
                for id in &group.item_ids {
                    if id.is_nil() || !members.insert(*id) {
                        return Err(EditError::Transport);
                    }
                    intersects_range |= ids.remove(id);
                }
                if !intersects_range {
                    return Err(EditError::Transport);
                }
            }
            if !ids.is_empty() {
                return Err(EditError::Transport);
            }
        }
        Ok(self)
    }
}

/// Accepted values for a bounded range in the main table's physical item order.
#[derive(Clone, Deserialize)]
pub struct TableWindow {
    pub offset: usize,
    pub board_revision: i64,
    pub view_revision: i64,
    #[serde(default)]
    pub search_revision: Option<Uuid>,
    pub items: Vec<SavedItem>,
    pub columns: ColumnTable,
    pub status: Option<StatusTable>,
}

impl TableWindow {
    pub const MAX_ROWS: usize = 128;
    pub fn checked_view(self, offset: usize, limit: usize) -> Result<Self, EditError> {
        if self.search_revision.is_none()
            || self.items.iter().any(|item| {
                item.group_id
                    .as_ref()
                    .is_none_or(|group| group.trim().is_empty())
            })
        {
            return Err(EditError::Transport);
        }
        self.checked(offset, limit)
    }

    /// Validate the bounded response to an exact projected-row request.
    pub fn checked_projected_item(self, item: Uuid) -> Result<Self, EditError> {
        if item.is_nil()
            || self.offset >= MainTableRead::MAX_WINDOWED_ROWS
            || self
                .items
                .first()
                .map_or(self.offset != 0, |row| row.id != item)
        {
            return Err(EditError::Transport);
        }
        let offset = self.offset;
        self.checked(offset, 1)
    }

    pub fn checked(mut self, offset: usize, limit: usize) -> Result<Self, EditError> {
        let mut revisions = HashMap::with_capacity(self.items.len());
        if self.offset != offset
            || self.board_revision != self.columns.board_revision
            || self.board_revision < 1
            || self.view_revision < 1
            || self
                .search_revision
                .is_some_and(|revision| revision.is_nil())
            || !(1..=Self::MAX_ROWS).contains(&limit)
            || self.items.len() > limit
            || self.items.iter().any(|item| {
                item.id.is_nil()
                    || item.revision < 1
                    || revisions.insert(item.id, item.revision).is_some()
            })
            || self
                .columns
                .cells
                .iter()
                .any(|cell| revisions.get(&cell.item_id) != Some(&cell.revision))
        {
            return Err(EditError::Transport);
        }
        let status_column = self
            .columns
            .columns
            .iter()
            .find(|column| column.kind == ColumnKind::Status);
        match (status_column, &self.status) {
            (None, None) => {}
            // A projected view can omit hidden Status values while retaining its
            // definition. A visible typed Status cell still requires the matching
            // compatibility table; ordinary unprojected snapshots remain complete.
            (Some(column), None)
                if self.search_revision.is_some()
                    && !self
                        .columns
                        .cells
                        .iter()
                        .any(|cell| cell.column_id == column.id) => {}
            (Some(column), Some(status))
                if column.id == status.column_id
                    && status.cells.len() == revisions.len()
                    && status
                        .cells
                        .iter()
                        .all(|cell| revisions.remove(&cell.item_id) == Some(cell.revision)) => {}
            _ => return Err(EditError::Transport),
        }
        self.columns = self.columns.checked()?;
        Ok(self)
    }
}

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

    /// Append one child under an accepted root row on the same board group.
    pub fn create_main_table_subitem(
        &self,
        board: Uuid,
        group: &str,
        parent: Uuid,
        id: Uuid,
        title: &str,
    ) -> Result<SavedItem, EditError> {
        if parent.is_nil() {
            return Err(EditError::InvalidDraft);
        }
        self.create_main_table_item_under(board, group, id, title, Some(parent))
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
        let group = |id: &str, count| MainTableGroup {
            subitem_count: 0,
            subitem_counts: Vec::new(),
            id: id.into(),
            name: id.into(),
            colour: "#234567".into(),
            revision: 1,
            collapsed: false,
            item_count: Some(count),
            items: Vec::new(),
            summaries: None,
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
        assert_eq!(read.groups()[0].items(), [item.clone()]);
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
