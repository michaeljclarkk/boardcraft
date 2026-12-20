use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<GlobalSearchPage, crate::EditError> {
        self.gql_as("POST", "/navigation/search", Some(serde_json::json!(input)))
            .map(|(data, _)| data)
    }

    pub fn export_global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<Vec<u8>, crate::EditError> {
        self.gql_as(
            "POST",
            "/navigation/search/export",
            Some(serde_json::json!(input)),
        )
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
