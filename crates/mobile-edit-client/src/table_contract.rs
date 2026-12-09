use super::{Deserialize, SavedItem, Uuid};

/// A column aggregate over the matching root items in a group.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct GroupColumnSummary {
    pub column_id: Uuid,
    pub label_id: Option<String>,
    pub count: usize,
    pub start: Option<String>,
    pub end: Option<String>,
    pub value: Option<String>,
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
