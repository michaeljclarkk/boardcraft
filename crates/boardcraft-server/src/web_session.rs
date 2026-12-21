//! Browser-only transport. A cookie travels across loopback ports; by itself it
//! cannot select a bearer. The second random half stays at the issuing origin.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

use boardcraft_account::Token;
use boardcraft_api::{DISPOSABLE_VIEWER, VIEWER_BOARD_PATH};
use tiny_http::{Header, Method, Request};
use uuid::Uuid;

use crate::{ApiError, ApiResult, Config, access, login, wire::WireRequest};

pub(super) const PREFIX: &str = "/web/api";
const BINDING: &str = "Boardcraft-Web";

pub(super) fn one<'a>(
    req: &'a dyn WireRequest,
    field: &'static str,
) -> Result<Option<&'a str>, u16> {
    let mut values = req.headers().iter().filter(|h| h.field.equiv(field));
    let value = values.next().map(|h| h.value.as_str());
    if values.next().is_some() {
        Err(400)
    } else {
        Ok(value)
    }
}

pub(super) struct Sessions {
    port: u16,
    cookie: String,
    disposable_viewer: bool,
}

impl Sessions {
    pub(super) fn new(port: u16, disposable_viewer: bool) -> Self {
        Self {
            port,
            cookie: format!("boardcraft-{port}"),
            disposable_viewer,
        }
    }

    /// The authority a request arrived on, for a same-origin browser session.
    ///
    /// A PC server is reached from the phone or another LAN machine by the
    /// PC's numeric IPv4 address, while the listener may be bound to loopback
    /// or a broader interface. Accept numeric IPv4 and `localhost` on this
    /// listener's port only; a DNS name is refused, so DNS rebinding cannot
    /// turn a public page into a same-origin caller. The browser must still
    /// prove the exact matching `Origin` for every `/web/api` request.
    fn origin(&self, req: &Request) -> Option<String> {
        let host = one(req, "Host").ok().flatten()?;
        let (name, port) = host.rsplit_once(':')?;
        let port: u16 = port.parse().ok()?;
        if port != self.port || name.is_empty() {
            return None;
        }
        if name.eq_ignore_ascii_case("localhost") {
            return Some(format!("http://localhost:{port}"));
        }
        let ip: std::net::Ipv4Addr = name.parse().ok()?;
        if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
            return None;
        }
        Some(format!("http://{ip}:{port}"))
    }

    pub(super) fn authority_matches(&self, req: &Request) -> bool {
        self.origin(req).is_some()
    }

    fn binding<'a>(&self, req: &'a Request, expected: &str) -> Result<&'a str, u16> {
        let origin = one(req, "Origin")?;
        if origin.is_some_and(|v| v != expected)
            || (*req.method() != Method::Get && origin.is_none())
            || one(req, "Sec-Fetch-Site")?.is_some_and(|v| v != "same-origin")
            || one(req, "Authorization")?.is_some()
        {
            return Err(403);
        }
        one(req, BINDING)?.ok_or(401)
    }

    fn pair(&self, req: &Request, binding: &str) -> Result<(Uuid, Uuid), u16> {
        let mut handles = one(req, "Cookie")?
            .unwrap_or("")
            .split(';')
            .filter_map(|part| part.trim().split_once('='))
            .filter(|(key, _)| *key == self.cookie);
        let parse = |v: &str| Uuid::parse_str(v).map_err(|_| 401u16);
        let pair = (parse(handles.next().ok_or(401u16)?.1)?, parse(binding)?);
        if handles.next().is_some() {
            return Err(401);
        }
        Ok(pair)
    }

    pub(super) fn event_actor(&self, req: &Request) -> Result<access::Actor, u16> {
        let origin = self.origin(req).ok_or(403u16)?;
        let binding = self.binding(req, &origin)?;
        let pair = self.pair(req, binding)?;
        Ok(access::Actor::Session(self.token(pair, &origin)?))
    }

    // Neither half is a bearer. Only the issuing origin can supply both.
    // Store only the resulting digest in account_sessions so restart, logout
    // and administrator revocation all follow the native session lifecycle.
    fn token(&self, pair: (Uuid, Uuid), origin: &str) -> Result<Token, u16> {
        let mut hash = Sha256::new();
        hash.update(b"boardcraft-web-v1");
        hash.update(origin.as_bytes());
        hash.update(pair.0.as_bytes());
        hash.update(pair.1.as_bytes());
        Token::from_encoded(&URL_SAFE_NO_PAD.encode(hash.finalize()))
            .map_err(access::account_status)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The browser request is bound to its explicit origin, listener, database and event hub"
    )]
    pub(super) fn dispatch(
        &self,
        req: &mut Request,
        path: &str,
        config: &Config,
        db: &mut postgres::Client,
        board: crate::BoardId,
        cookie_out: &mut Option<Header>,
        hub: &crate::realtime::Hub,
    ) -> ApiResult<ApiError> {
        let origin = self.origin(req).ok_or(403u16)?;
        let binding = self.binding(req, &origin)?;
        if path == VIEWER_BOARD_PATH {
            return if self.disposable_viewer
                && *req.method() == Method::Get
                && binding == DISPOSABLE_VIEWER
            {
                Ok((serde_json::to_vec(&board.as_uuid()).unwrap(), None))
            } else {
                Err(404.into())
            };
        }
        if self.disposable_viewer {
            return if binding == DISPOSABLE_VIEWER {
                board_request(
                    req,
                    path,
                    config,
                    db,
                    board,
                    access::Actor::ReviewOwner,
                    hub,
                )
            } else {
                Err(403.into())
            };
        }
        if path == "/session/forgot-password" && binding == "login" {
            return crate::teams::forgot(db, req).map_err(ApiError::from);
        }
        if matches!(path, "/session" | "/session/setup") && *req.method() == Method::Post {
            if binding != "login" {
                return Err(403.into());
            }
            let pair = (Uuid::new_v4(), Uuid::new_v4());
            let token = self.token(pair, &origin)?;
            if path == "/session/setup" {
                if one(req, "Content-Type")?.and_then(|v| v.split(';').next())
                    != Some("application/json")
                {
                    return Err(415.into());
                }
                let setup = serde_json::from_slice(&crate::read_body(req, 64 * 1024)?)
                    .map_err(|_| 400u16)?;
                let board = crate::setup::complete(db, setup, &token)?;
                *cookie_out = Some(self.set_cookie(&pair.0.to_string()));
                return Ok((serde_json::to_vec(&(pair.1, board)).unwrap(), None));
            }
            let issued = login(config, req)?;
            if !boardcraft_account::rotate_token(&mut *db, &issued, &token)
                .map_err(access::account_status)?
            {
                return Err(401u16.into());
            }
            *cookie_out = Some(self.set_cookie(&pair.0.to_string()));
            return Ok((serde_json::to_vec(&pair.1).unwrap(), None));
        }
        let pair = self.pair(req, binding)?;
        let token = self.token(pair, &origin)?;
        match (req.method(), path) {
            (&Method::Get, "/session") => crate::resolve_session(db, &token)
                .map(|body| (body, None))
                .map_err(ApiError::from),
            (&Method::Post, "/session/logout") => {
                boardcraft_account::revoke(config, &token).map_err(access::account_status)?;

                *cookie_out = Some(self.set_cookie(""));
                Ok((b"null".to_vec(), None))
            }
            _ => board_request(
                req,
                path,
                config,
                db,
                board,
                access::Actor::Session(token),
                hub,
            ),
        }
    }

    fn set_cookie(&self, value: &str) -> Header {
        Header::from_bytes(
            "Set-Cookie",
            format!(
                "{}={value}; Path={PREFIX}; HttpOnly; SameSite=Strict; Max-Age={}",
                self.cookie,
                if value.is_empty() { 0 } else { 34560000 }
            ),
        )
        .unwrap()
    }
}

fn board_request(
    req: &mut Request,
    path: &str,
    config: &Config,
    db: &mut postgres::Client,
    board: crate::BoardId,
    actor: access::Actor,
    hub: &crate::realtime::Hub,
) -> ApiResult<ApiError> {
    let _ = path;
    crate::dispatch(config, db, board, crate::Mode::Web, req, hub, Some(actor))
}
