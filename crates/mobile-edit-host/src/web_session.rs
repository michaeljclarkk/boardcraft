//! Browser-only transport. A cookie travels across loopback ports; by itself it
//! cannot select a bearer. The second random half stays at the issuing origin.
use std::collections::HashMap;
use std::sync::Mutex;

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
    // A reserved login counts toward the cap while password verification runs.
    // No database or network work holds this lock.
    pairs: Mutex<HashMap<(Uuid, Uuid), Option<Token>>>,
    disposable_viewer: bool,
}

impl Sessions {
    pub(super) fn new(host: std::net::Ipv4Addr, port: u16, disposable_viewer: bool) -> Self {
        let authority = format!("{host}:{port}");
        Self {
            origin: format!("http://{authority}"),
            authority,
            cookie: format!("boardcraft-{}", Uuid::new_v4()),
            pairs: Mutex::new(HashMap::new()),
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
        self.pairs
            .lock()
            .map_err(|_| 500u16)?
            .get(&pair)
            .cloned()
            .flatten()
            .map(access::Actor::Session)
            .ok_or(401)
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
            return crate::teams::forgot(db,req).map_err(ApiError::from);
        }
        if path == "/session" && *req.method() == Method::Post {
            if binding != "login" {
                return Err(403.into());
            }
            let pair = (Uuid::new_v4(), Uuid::new_v4());
            {
                let mut pairs = self.pairs.lock().map_err(|_| 500u16)?;
                if pairs.len() >= 256 {
                    return Err(503.into());
                }
                pairs.insert(pair, None);
            }
            let result = login(config, req);
            {
                let mut pairs = self.pairs.lock().map_err(|_| 500u16)?;
                match result {
                    Ok(token) => {
                        pairs.insert(pair, Some(token));
                    }
                    Err(status) => {
                        pairs.remove(&pair);
                        return Err(status.into());
                    }
                }
            }
            *cookie_out = Some(self.set_cookie(&pair.0.to_string()));
            return Ok((serde_json::to_vec(&pair.1).unwrap(), None));
        }
        let pair = self.pair(req, binding)?;
        let token = self
            .pairs
            .lock()
            .map_err(|_| 500u16)?
            .get(&pair)
            .cloned()
            .flatten()
            .ok_or(401u16)?;
        let result = match (req.method(), path) {
            (&Method::Get, "/session") => crate::resolve_session(db, &token)
                .map(|body| (body, None))
                .map_err(ApiError::from),
            (&Method::Post, "/session/logout") => {
                boardcraft_account::revoke(config, &token).map_err(access::account_status)?;
                self.pairs.lock().map_err(|_| 500u16)?.remove(&pair);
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
        };
        if matches!(result, Err(ApiError::Status(401))) {
            self.pairs.lock().map_err(|_| 500u16)?.remove(&pair);
        }
        result
    }

    fn set_cookie(&self, value: &str) -> Header {
        Header::from_bytes(
            "Set-Cookie",
            format!(
                "{}={value}; Path={PREFIX}; HttpOnly; SameSite=Strict",
                self.cookie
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
