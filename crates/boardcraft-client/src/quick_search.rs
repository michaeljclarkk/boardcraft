use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn quick_search(
        &self,
        query: &str,
        offset: usize,
    ) -> Result<QuickSearchPage, crate::EditError> {
        let (page, _) = self.gql_as("GET", &quick_search_path(query, offset), None)?;
        Ok(page)
    }

    pub fn record_quick_search_visit(
        &self,
        kind: QuickSearchKind,
        id: Uuid,
        query: &str,
    ) -> Result<(), crate::EditError> {
        let (accepted, _): (bool, _) = self.gql_as(
            "PUT",
            "/navigation/quick-search/visit",
            Some(serde_json::json!({ "kind": kind, "id": id, "query": query })),
        )?;
        if accepted {
            Ok(())
        } else {
            Err(crate::EditError::HostFault)
        }
    }
}
