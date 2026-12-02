use crate::{BoardColumn, SavedItem, StatusChoice, TypedCell};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    #[default]
    Classic,
    Quick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchResultKind {
    Board,
    #[default]
    Item,
    Update,
    File,
    Person,
    Tag,
    Document,
    Workspace,
    Dashboard,
    Agent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchRelation {
    #[default]
    Any,
    AssignedToMe,
    MentionedMe,
    MyFiles,
    ArchivedBoards,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchSort {
    #[default]
    Relevance,
    Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateSearchFilter {
    IMentioned,
    IWrote,
    HasAttachments,
    HasLinks,
    IsReply,
    IDidNotReply,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchFileType {
    Image,
    Word,
    PowerPoint,
    Excel,
    Pdf,
    Zip,
    Music,
    Video,
    Plain,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlobalSearchInput {
    pub query: String,
    pub mode: SearchMode,
    pub types: Vec<SearchResultKind>,
    pub workspace_ids: Vec<Uuid>,
    pub board_ids: Vec<Uuid>,
    pub group_ids: Vec<String>,
    pub person_ids: Vec<String>,
    pub relation: SearchRelation,
    pub sort: SearchSort,
    pub include_archived: bool,
    pub post_filters: Vec<UpdateSearchFilter>,
    pub file_types: Vec<SearchFileType>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub offset: usize,
    pub limit: usize,
}

impl Default for GlobalSearchInput {
    fn default() -> Self {
        Self {
            query: String::new(),
            mode: SearchMode::Classic,
            types: Vec::new(),
            workspace_ids: Vec::new(),
            board_ids: Vec::new(),
            group_ids: Vec::new(),
            person_ids: Vec::new(),
            relation: SearchRelation::Any,
            sort: SearchSort::Relevance,
            include_archived: false,
            post_filters: Vec::new(),
            file_types: Vec::new(),
            date_from: None,
            date_to: None,
            offset: 0,
            limit: 30,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalSearchResult {
    pub key: String,
    pub kind: SearchResultKind,
    pub title: String,
    pub snippet: String,
    pub href: String,
    pub workspace_id: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub board_id: Option<Uuid>,
    pub board_name: Option<String>,
    pub item_id: Option<Uuid>,
    pub item_name: Option<String>,
    pub group_id: Option<String>,
    pub group_name: Option<String>,
    pub post_id: Option<Uuid>,
    pub file_id: Option<Uuid>,
    pub document_column_id: Option<String>,
    pub person_id: Option<String>,
    pub created_at: Option<String>,
    pub is_subitem: bool,
    pub archived: bool,
    pub content_type: Option<String>,
    pub file_size: Option<i64>,
    pub author_id: Option<String>,
    pub author_name: Option<String>,
    pub person_kind: Option<String>,
    pub person_role: Option<String>,
    pub person_source: Option<String>,
    pub post_is_reply: bool,
    pub parent_post_id: Option<Uuid>,
    pub attachments: Vec<SearchAttachmentPreview>,
    pub attachment_count: usize,
    pub has_more_attachments: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchAttachmentPreview {
    pub id: Uuid,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    pub href: String,
    pub available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalSearchPage {
    pub results: Vec<GlobalSearchResult>,
    pub total_count: usize,
    pub has_more: bool,
    pub offset: usize,
    pub issues: Vec<String>,
    pub board_tables: Vec<SearchBoardTable>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchBoardTable {
    pub board_id: Uuid,
    pub board_name: String,
    pub groups: Vec<SearchBoardGroup>,
    pub columns: Vec<BoardColumn>,
    pub items: Vec<SavedItem>,
    pub cells: Vec<TypedCell>,
    pub people: Vec<SearchPersonChoice>,
    pub labels: Vec<SearchStatusLabels>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchBoardGroup {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchStatusLabels {
    pub column_id: Uuid,
    pub choices: Vec<StatusChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedGlobalSearch {
    pub id: Uuid,
    pub name: String,
    pub input: GlobalSearchInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentGlobalSearch {
    pub id: Uuid,
    pub query: String,
    pub input: GlobalSearchInput,
    pub last_used_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPersonChoice {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchScopeChoice {
    pub id: String,
    pub name: String,
    pub workspace_id: Option<Uuid>,
    pub board_id: Option<Uuid>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchScopeChoicePage {
    pub choices: Vec<SearchScopeChoice>,
    pub total_count: usize,
    pub has_more: bool,
    pub offset: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHome {
    pub use_quick_search_for_toolbar: bool,
    pub saved_searches: Vec<SavedGlobalSearch>,
    pub recent_searches: Vec<RecentGlobalSearch>,
    pub recently_visited: Vec<GlobalSearchResult>,
    pub people: Vec<SearchPersonChoice>,
    pub workspaces: Vec<SearchScopeChoice>,
    pub boards: Vec<SearchScopeChoice>,
    pub groups: Vec<SearchScopeChoice>,
    pub has_more_people: bool,
    pub has_more_workspaces: bool,
    pub has_more_boards: bool,
    pub has_more_groups: bool,
    pub favorites: Vec<GlobalSearchResult>,
}

pub fn search_choices_path(path: &str, query: &str, offset: usize) -> String {
    format!(
        "/navigation/search/{path}?query={}&offset={offset}",
        crate::encode_query(query)
    )
}

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<GlobalSearchPage, crate::EditError> {
        self.gql_as("POST", "/navigation/search", Some(serde_json::json!(input)))
            .map(|(data, _)| data)
    }

    pub fn search_home(&self) -> Result<SearchHome, crate::EditError> {
        self.gql_as("GET", "/navigation/search/home", None)
            .map(|(data, _)| data)
    }

    pub fn save_global_search(
        &self,
        id: Uuid,
        name: &str,
        input: &GlobalSearchInput,
    ) -> Result<SavedGlobalSearch, crate::EditError> {
        self.gql_as(
            "PUT",
            "/navigation/search/saved",
            Some(serde_json::json!({ "id": id, "name": name, "input": input })),
        )
        .map(|(data, _)| data)
    }

    pub fn delete_global_search(&self, id: Uuid) -> Result<(), crate::EditError> {
        self.search_change("DELETE", &format!("/navigation/search/saved/{id}"), None)
    }

    pub fn remember_global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<(), crate::EditError> {
        self.search_change(
            "PUT",
            "/navigation/search/recent",
            Some(serde_json::json!(input)),
        )
    }

    pub fn clear_recent_searches(&self) -> Result<(), crate::EditError> {
        self.search_change("DELETE", "/navigation/search/recent", None)
    }

    pub fn set_quick_search_for_toolbar(&self, value: bool) -> Result<(), crate::EditError> {
        self.search_change(
            "PUT",
            "/navigation/search/preference",
            Some(serde_json::json!(value)),
        )
    }

    pub fn search_suggestions(&self, query: &str) -> Result<Vec<String>, crate::EditError> {
        self.gql_as("GET", &search_choices_path("suggestions", query, 0), None)
            .map(|(data, _)| data)
    }

    pub fn search_workspace_choices(
        &self,
        query: &str,
        offset: usize,
    ) -> Result<SearchScopeChoicePage, crate::EditError> {
        self.gql_as(
            "GET",
            &search_choices_path("workspaces", query, offset),
            None,
        )
        .map(|(data, _)| data)
    }

    fn search_change(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(), crate::EditError> {
        let (accepted, _): (bool, _) = self.gql_as(method, path, body)?;
        accepted.then_some(()).ok_or(crate::EditError::HostFault)
    }
}
