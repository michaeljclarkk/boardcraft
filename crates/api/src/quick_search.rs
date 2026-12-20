//! Quick Search results scoped to the signed-in reader.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickSearchKind {
    Board,
    Item,
    Workspace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuickSearchRow {
    pub kind: QuickSearchKind,
    pub id: Uuid,
    pub board_id: Option<Uuid>,
    pub title: String,
    pub subtitle: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuickSearchPage {
    pub rows: Vec<QuickSearchRow>,
    pub recents: Vec<String>,
    pub total: usize,
    pub has_more: bool,
}

/// The shared operation key for Quick Search reads.
pub fn quick_search_path(query: &str, offset: usize) -> String {
    format!(
        "/navigation/quick-search?query={}&offset={offset}",
        crate::encode_query(query)
    )
}
