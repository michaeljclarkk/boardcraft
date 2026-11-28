//! Platform storage boundary. Only pass validated bearers across JNI, never credentials.
use super::{Connection, session_store};
use boardcraft_mobile_edit_client::{EditClient, EditError, ServerAddress};
use gpui_mobile::android::jni::{activity, with_env};

pub enum SessionError {
    Local,
    Remote(EditError),
}

impl From<EditError> for SessionError {
    fn from(error: EditError) -> Self {
        Self::Remote(error)
    }
}

enum Operation<'a> {
    Load,
    Save(&'a str),
    Forget,
}

fn storage(address: ServerAddress, op: Operation) -> Result<Option<String>, SessionError> {
    let origin = address.origin();
    let action = match op {
        Operation::Load => "load",
        Operation::Save(_) => "save",
        Operation::Forget => "forget",
    };
    with_env(|env| {
        let app = activity(env)?;
        let result = match op {
            Operation::Load => session_store::load(env, &app, &origin),
            Operation::Save(encoded) => {
                session_store::save(env, &app, &origin, encoded).map(|()| None)
            }
            Operation::Forget => session_store::forget(env, &app, &origin).map(|()| None),
        };
        result.map_err(|_| {
            env.exception_clear();
            "Session storage unavailable".to_owned()
        })
    })
    .map_err(|_| {
        eprintln!("Session store {action} failed for {origin}");
        SessionError::Local
    })
}

fn load(address: ServerAddress) -> Result<Option<EditClient>, SessionError> {
    storage(address, Operation::Load)?
        .map(|s| EditClient::with_bearer_at(address, &s).map_err(|_| SessionError::Local))
        .transpose()
}

pub fn save(address: ServerAddress, encoded: &str) -> Result<(), SessionError> {
    storage(address, Operation::Save(encoded)).map(drop)
}

pub fn forget(address: ServerAddress) -> Result<(), SessionError> {
    storage(address, Operation::Forget).map(drop)
}

pub enum Open {
    Missing,
    Unreadable,
    Rejected,
    Unavailable,
    Ready(EditClient),
}

/// Called only on a worker. Issuance, cold launch and explicit retry all pass
/// through fresh account resolution, followed by a separately authorized read.
pub fn open(conn: Connection, issued: Option<EditClient>) -> Open {
    let client = match issued {
        Some(c) => c,
        None => match load(conn.address) {
            Ok(Some(c)) => c,
            Ok(None) => return Open::Missing,
            Err(_) => return Open::Unreadable,
        },
    };
    match client.resolve() {
        Ok(()) => (),
        Err(EditError::SessionRejected) => return Open::Rejected,
        Err(_) => return Open::Unavailable,
    }
    // Workspace performs the ordinary selected-board/list read for every host.
    Open::Ready(client)
}
