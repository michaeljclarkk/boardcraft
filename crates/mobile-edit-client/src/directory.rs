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
    /// Tag suggestions are scoped and authorized by the host, with at most 50 results.
    pub fn list_tags(&self, board: Uuid, query: &str) -> Result<Vec<String>, super::EditError> {
        let url = format!(
            "{}/navigation/tags/{board}?q={}",
            self.origin(),
            encode_query(query)
        );
        let mut response = self
            .authorize(self.http.get(url))
            .config()
            .http_status_as_error(false)
            .build()
            .call()
            .map_err(super::request_error)?;
        let status = response.status().as_u16();
        if status == 422 {
            return Err(super::columns::read_validation_error(response.body_mut()));
        }
        if (400..600).contains(&status) {
            return Err(super::request_error(ureq::Error::StatusCode(status)));
        }
        super::decode(Ok(response))
    }

    /// Blank lists the whole directory; the host applies the same substring rule.
    pub fn list_users(&self, query: &str) -> Result<Vec<DirectoryUser>, super::EditError> {
        let url = if query.is_empty() {
            format!("{}/navigation/users", self.origin())
        } else {
            format!(
                "{}/navigation/users?q={}",
                self.origin(),
                encode_query(query)
            )
        };
        super::decode(self.authorize(self.http.get(url)).call())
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
