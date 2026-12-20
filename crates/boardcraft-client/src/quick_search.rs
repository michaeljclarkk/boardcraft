use crate::*;

#[cfg(not(target_family = "wasm"))]
impl crate::EditClient {
    pub fn quick_search(
        &self,
        query: &str,
        offset: usize,
    ) -> Result<QuickSearchPage, crate::EditError> {
        self.send_op_value(ops::quick_search::search(query, offset)?)
    }

    pub fn record_quick_search_visit(
        &self,
        kind: QuickSearchKind,
        id: Uuid,
        query: &str,
    ) -> Result<(), crate::EditError> {
        let (accepted, _): (bool, _) =
            self.send_op(ops::quick_search::record_visit(kind, id, query)?)?;
        ops::quick_search::checked_visit(accepted)
    }
}
