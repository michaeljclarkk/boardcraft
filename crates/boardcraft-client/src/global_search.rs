use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<GlobalSearchPage, crate::EditError> {
        self.send_op_value(ops::global_search::search(input)?)
    }

    pub fn export_global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<Vec<u8>, crate::EditError> {
        self.send_op_value(ops::global_search::export(input)?)
    }
    pub fn search_home(&self) -> Result<SearchHome, crate::EditError> {
        self.send_op_value(ops::global_search::home()?)
    }

    pub fn save_global_search(
        &self,
        id: Uuid,
        name: &str,
        input: &GlobalSearchInput,
    ) -> Result<SavedGlobalSearch, crate::EditError> {
        self.send_op_value(ops::global_search::save(id, name, input)?)
    }

    pub fn delete_global_search(&self, id: Uuid) -> Result<(), crate::EditError> {
        self.search_change(ops::global_search::delete_saved(id)?)
    }

    pub fn remember_global_search(
        &self,
        input: &GlobalSearchInput,
    ) -> Result<(), crate::EditError> {
        self.search_change(ops::global_search::remember_recent(input)?)
    }

    pub fn clear_recent_searches(&self) -> Result<(), crate::EditError> {
        self.search_change(ops::global_search::clear_recent()?)
    }

    pub fn set_quick_search_for_toolbar(&self, value: bool) -> Result<(), crate::EditError> {
        self.search_change(ops::global_search::set_toolbar_preference(value)?)
    }

    pub fn search_suggestions(&self, query: &str) -> Result<Vec<String>, crate::EditError> {
        self.send_op_value(ops::global_search::suggestions(query)?)
    }

    pub fn search_workspace_choices(
        &self,
        query: &str,
        offset: usize,
    ) -> Result<SearchScopeChoicePage, crate::EditError> {
        self.send_op_value(ops::global_search::workspace_choices(query, offset)?)
    }

    fn search_change(&self, spec: ops::RequestSpec) -> Result<(), crate::EditError> {
        let (accepted, _): (bool, _) = self.send_op(spec)?;
        ops::global_search::checked_change(accepted)
    }
}
