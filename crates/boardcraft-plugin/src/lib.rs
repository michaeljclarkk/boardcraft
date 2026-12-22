//! Blocking client for the Boardcraft extension API.
//!
//! Register by installing `boardcraft.toml` in the server's `custom_plugins/<id>/`.
//! An operator supplies a board grant and token separately. Start your own process
//! with the trusted server origin and that token. Nothing runs inside Boardcraft.
//!
//! ```no_run
//! use boardcraft_plugin::{Plugin, Uuid};
//!
//! fn follow(plugin: &Plugin, board: Uuid) -> Result<(), boardcraft_plugin::Error> {
//!     let mut events = plugin.watch_titles(board)?;
//!     loop {
//!         println!("{} titles", plugin.titles(board)?.titles.len());
//!         events.next_event()?;
//!     }
//! }
//! ```

use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

pub use boardcraft_api::plugins::{
    API_VERSION, BoardTitles, Manifest, Permission, TitlesChanged, automation, ui,
};
use boardcraft_api::plugins::{events_path, titles_path};
use ureq::http::{HeaderValue, Uri};
pub use uuid::Uuid;

/// Failures never include the bearer token or board contents.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Expected a trusted HTTPS origin or literal loopback HTTP origin.
    InvalidOrigin,
    /// Invalid header value or rejected installation credential.
    Unauthorized,
    /// Check the manifest, operator grant and current board access.
    Forbidden,
    /// The endpoint was missing or used an unexpected protocol.
    Incompatible,
    /// The server refused to return a partial snapshot.
    TooManyTitles,
    /// Other HTTP status.
    Http(u16),
    /// Network or TLS failure.
    Connection,
    /// The feed ended. Check access before subscribing again.
    Disconnected,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidOrigin => "use an HTTPS origin or loopback HTTP without a path",
            Self::Unauthorized => "check installation and plugin token for revocation",
            Self::Forbidden => "check requested permissions, grant and board access",
            Self::Incompatible => "expected Boardcraft extension API v1",
            Self::TooManyTitles => "board exceeds the title limit",
            Self::Http(code) => return write!(f, "Boardcraft returned HTTP {code}"),
            Self::Connection => "could not reach Boardcraft securely",
            Self::Disconnected => "event stream closed, check access before restarting",
        })
    }
}

impl std::error::Error for Error {}

/// One independently authenticated installation.
pub struct Plugin {
    origin: String,
    authorization: HeaderValue,
    http: ureq::Agent,
}

impl Plugin {
    /// Configure the client without contacting the server. Every request
    /// authenticates separately. Never take the origin from plugin input.
    pub fn new(origin: &str, token: &str) -> Result<Self, Error> {
        let uri: Uri = origin.parse().map_err(|_| Error::InvalidOrigin)?;
        let authority = uri.authority().ok_or(Error::InvalidOrigin)?;
        let local = matches!(uri.host(), Some("127.0.0.1" | "[::1]"));
        if origin.contains('#')
            || authority.as_str().contains('@')
            || uri.path() != "/"
            || uri.query().is_some()
            || !(uri.scheme_str() == Some("https") || (local && uri.scheme_str() == Some("http")))
        {
            return Err(Error::InvalidOrigin);
        }
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| Error::Unauthorized)?;
        authorization.set_sensitive(true);
        let http = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(15)))
            .build()
            .into();
        Ok(Self {
            origin: origin.trim_end_matches('/').into(),
            authorization,
            http,
        })
    }

    fn get(&self, path: String, mime: &str) -> Result<ureq::Body, Error> {
        let response = self
            .http
            .get(format!("{}{path}", self.origin))
            .header("Authorization", self.authorization.clone())
            .call()
            .map_err(|error| match error {
                ureq::Error::StatusCode(401) => Error::Unauthorized,
                ureq::Error::StatusCode(403) => Error::Forbidden,
                ureq::Error::StatusCode(404) => Error::Incompatible,
                ureq::Error::StatusCode(413) => Error::TooManyTitles,
                ureq::Error::StatusCode(status) => Error::Http(status),
                _ => Error::Connection,
            })?;
        if response.status() != 200 || response.body().mime_type() != Some(mime) {
            return Err(Error::Incompatible);
        }
        Ok(response.into_body())
    }

    /// Read active item and subitem titles with [Permission::ReadTitles].
    pub fn titles(&self, board: Uuid) -> Result<BoardTitles, Error> {
        let snapshot: BoardTitles = self
            .get(titles_path(board), "application/json")?
            .read_json()
            .map_err(|_| Error::Incompatible)?;
        if snapshot.board_id != board {
            return Err(Error::Incompatible);
        }
        Ok(snapshot)
    }

    /// Subscribe before reading. Requires both title permissions. Opening a
    /// new subscription replaces the previous one for this installation.
    pub fn watch_titles(&self, board: Uuid) -> Result<Events, Error> {
        let body = self.get(events_path(board), "text/event-stream")?;
        Ok(Events {
            board,
            stream: BufReader::new(body.into_reader()),
        })
    }
}

/// Live rename hints. Drop to disconnect. There is no replay.
pub struct Events {
    board: Uuid,
    stream: BufReader<ureq::BodyReader<'static>>,
}

impl Events {
    /// Block until a committed rename or disconnection. Discard this stream
    /// after an error. On reconnect, read a new snapshot.
    pub fn next_event(&mut self) -> Result<TitlesChanged, Error> {
        let mut line = String::new();
        loop {
            line.clear();
            // Allow padded heartbeat comments while bounding malformed frames.
            let count = self
                .stream
                .by_ref()
                .take(16 * 1024)
                .read_line(&mut line)
                .map_err(|_| Error::Disconnected)?;
            if count == 0 {
                return Err(Error::Disconnected);
            }
            if !line.ends_with('\n') {
                return Err(Error::Incompatible);
            }
            if line.starts_with(':') || line.trim().is_empty() {
                continue;
            }
            let json = line.strip_prefix("data:").ok_or(Error::Incompatible)?;
            let event: TitlesChanged =
                serde_json::from_str(json).map_err(|_| Error::Incompatible)?;
            if event.board_id != self.board {
                return Err(Error::Incompatible);
            }
            return Ok(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_require_a_trusted_origin() {
        for origin in [
            "http://example.org",
            "http://127.0.0.1@example.org",
            "https://example.org/?query",
            "https://example.org/path",
        ] {
            assert!(matches!(
                Plugin::new(origin, "token"),
                Err(Error::InvalidOrigin)
            ));
        }
        for origin in ["http://127.0.0.1:5086", "https://example.org/"] {
            assert!(Plugin::new(origin, "token").is_ok());
        }
    }

    #[test]
    fn only_accept_events_for_the_subscribed_board() {
        let board = Uuid::nil();
        let body = ureq::Body::builder().data(format!(
            ": ready\n\ndata: {{\"board_id\":\"{board}\"}}\n\ndata: {{\"board_id\":\"{}\"}}\n\n",
            Uuid::max()
        ));
        let mut events = Events {
            board,
            stream: BufReader::new(body.into_reader()),
        };
        assert_eq!(events.next_event().unwrap().board_id, board);
        assert_eq!(events.next_event().unwrap_err(), Error::Incompatible);
    }
}
