use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn directory(
        &self,
        request: crate::teams::DirectoryRequest,
    ) -> Result<crate::teams::DirectoryPage, super::EditError> {
        self.send_op_value(ops::directory::directory(&request)?)
    }

    /// Tag suggestions are scoped and authorized by the host, with at most 50 results.
    pub fn list_tags(&self, board: Uuid, query: &str) -> Result<Vec<String>, super::EditError> {
        self.send_op_value(ops::directory::list_tags(board, query)?)
    }

    /// Blank lists the whole directory; the host applies the same substring rule.
    pub fn list_users(&self, query: &str) -> Result<Vec<DirectoryUser>, super::EditError> {
        self.send_op_value(ops::directory::list_users(query)?)
    }
}
