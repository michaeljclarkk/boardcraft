use super::{Deserialize, SavedItem, Uuid};

/// A column aggregate over the matching root items in a group.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct GroupColumnSummary {
    #[serde(default)]
    pub group_id: Option<String>,
    pub column_id: Uuid,
    pub label_id: Option<String>,
    pub count: usize,
    pub start: Option<String>,
    pub end: Option<String>,
    pub value: Option<String>,
}

/// One parent row's total subitem count, carried with the group structure.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SubitemCount {
    pub item_id: Uuid,
    pub count: usize,
}

/// Shared selected-board group response for native and wasm transports.
#[derive(Clone, Deserialize)]
pub struct MainTableGroup {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(alias = "color")]
    pub(crate) colour: String,
    pub(crate) revision: i64,
    pub(crate) collapsed: bool,
    pub(crate) item_count: Option<usize>,
    #[serde(default)]
    pub(crate) subitem_count: usize,
    #[serde(default)]
    pub(crate) subitem_counts: Vec<SubitemCount>,
    #[serde(default)]
    pub(crate) items: Vec<SavedItem>,
    pub(crate) summaries: Option<Vec<GroupColumnSummary>>,
}

impl MainTableGroup {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn colour(&self) -> &str {
        &self.colour
    }
    pub fn revision(&self) -> i64 {
        self.revision
    }
    pub fn is_collapsed(&self) -> bool {
        self.collapsed
    }
    pub fn items(&self) -> &[SavedItem] {
        &self.items
    }
    pub fn update_loaded_item(&mut self, saved: &SavedItem) -> bool {
        let Some(current) = self.items.iter_mut().find(|row| row.id == saved.id) else {
            return false;
        };
        if current.revision <= saved.revision {
            current.clone_from(saved);
        }
        true
    }

    pub fn insert_loaded_items(&mut self, index: usize, items: Vec<SavedItem>) {
        // accept_item_append already recorded a newly inserted item at the end.
        if let [item] = items.as_slice()
            && self.items.last().is_some_and(|tail| tail.id == item.id)
        {
            self.items.pop();
        }
        debug_assert!(self.items.len() + items.len() <= self.item_count());
        self.items.splice(index..index, items);
    }

    pub fn replace_loaded_items(&mut self, items: Vec<SavedItem>) {
        debug_assert!(items.len() <= self.item_count());
        self.items = items;
    }
    /// The parent row's true subitem total, independent of loaded windows.
    pub fn subitem_count_for(&self, item: Uuid) -> usize {
        self.subitem_counts
            .iter()
            .find(|count| count.item_id == item)
            .map_or(0, |count| count.count)
    }
    pub fn has_subitem_counts(&self) -> bool {
        !self.subitem_counts.is_empty()
    }
    pub fn item_count(&self) -> usize {
        self.item_count.unwrap_or(self.items.len())
    }
    /// The root rows shown by this group; subitems are nested under them.
    pub fn root_count(&self) -> usize {
        self.item_count().saturating_sub(self.subitem_count)
    }
    pub fn subitem_count(&self) -> usize {
        self.subitem_count
    }
    pub fn summaries(&self) -> Option<&[GroupColumnSummary]> {
        self.summaries.as_deref()
    }
}
