//! Browser-only transport. A cookie travels across loopback ports; by itself it
//! cannot select a bearer. The second random half stays at the issuing origin.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

use boardcraft_account::Token;
use boardcraft_mobile_edit_client::{DISPOSABLE_VIEWER, VIEWER_BOARD_PATH};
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
    authority: String,
    origin: String,
    cookie: String,
    disposable_viewer: bool,
}

impl Sessions {
    pub(super) fn new(host: std::net::Ipv4Addr, port: u16, disposable_viewer: bool) -> Self {
        let authority = format!("{host}:{port}");
        Self {
            origin: format!("http://{authority}"),
            authority,
            cookie: format!("boardcraft-{port}"),
            disposable_viewer,
        }
    }

    pub(super) fn authority_matches(&self, req: &Request) -> bool {
        one(req, "Host") == Ok(Some(self.authority.as_str()))
    }

    fn binding<'a>(&self, req: &'a Request) -> Result<&'a str, u16> {
        let origin = one(req, "Origin")?;
        if origin.is_some_and(|v| v != self.origin)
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
        let binding = self.binding(req)?;
        let pair = self.pair(req, binding)?;
        Ok(access::Actor::Session(self.token(pair)?))
    }

    // Neither half is a bearer. Only the issuing origin can supply both.
    // Store only the resulting digest in account_sessions so restart, logout
    // and administrator revocation all follow the native session lifecycle.
    fn token(&self, pair: (Uuid, Uuid)) -> Result<Token, u16> {
        let mut hash = Sha256::new();
        hash.update(b"boardcraft-web-v1");
        hash.update(self.origin.as_bytes());
        hash.update(pair.0.as_bytes());
        hash.update(pair.1.as_bytes());
        Token::from_encoded(&URL_SAFE_NO_PAD.encode(hash.finalize()))
            .map_err(access::account_status)
    }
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
        let binding = self.binding(req)?;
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
        if path == "/session" && *req.method() == Method::Post {
            if binding != "login" {
                return Err(403.into());
            }
            let pair = (Uuid::new_v4(), Uuid::new_v4());
            let token = self.token(pair)?;
            let issued = login(config, req)?;
            let updated = db
                .execute(
                    "UPDATE account_sessions SET token_digest=$1 WHERE token_digest=$2",
                    &[&token.digest_bytes(), &issued.digest_bytes()],
                )
                .map_err(|_| 503u16)?;
            if updated != 1 {
                return Err(401u16.into());
            }
            *cookie_out = Some(self.set_cookie(&pair.0.to_string()));
            return Ok((serde_json::to_vec(&pair.1).unwrap(), None));
        }
        let pair = self.pair(req, binding)?;
        let token = self.token(pair)?;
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
