//! People directory reads shared by the desktop window and the browser shell.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryUser {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: String,
    pub active: bool,
    pub teams: Vec<String>,
}

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn directory(
        &self,
        request: crate::teams::DirectoryRequest,
    ) -> Result<crate::teams::DirectoryPage, super::EditError> {
        let body = serde_json::to_value(request).map_err(|_| super::EditError::InvalidDraft)?;
        self.gql_as("POST", "/navigation/directory", Some(body))
            .map(|(page, _)| page)
    }

    /// Tag suggestions are scoped and authorized by the host, with at most 50 results.
    pub fn list_tags(&self, board: Uuid, query: &str) -> Result<Vec<String>, super::EditError> {
        let path = format!("/navigation/tags/{board}?q={}", encode_query(query));
        let (tags, _): (Vec<String>, _) = self.gql_as("GET", &path, None)?;
        Ok(tags)
    }

    /// Blank lists the whole directory; the host applies the same substring rule.
    pub fn list_users(&self, query: &str) -> Result<Vec<DirectoryUser>, super::EditError> {
        let path = if query.is_empty() {
            "/navigation/users".to_owned()
        } else {
            format!("/navigation/users?q={}", encode_query(query))
        };
        let (users, _): (Vec<DirectoryUser>, _) = self.gql_as("GET", &path, None)?;
        Ok(users)
    }
}

/// Encode an exact directory or tag search as one query value on every transport.
pub fn encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
