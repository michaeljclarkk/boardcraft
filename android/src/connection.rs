use boardcraft_client::ServerAddress;
use gpui_mobile::android::jni::{activity, get_string, with_env};
use jni::{jni_sig, jni_str, objects::JValue};
use std::net::{Ipv4Addr, SocketAddrV4};
use uuid::Uuid;

fn storage_file() -> Option<std::path::PathBuf> {
    with_env(|env| {
        let activity = activity(env)?;
        let directory = env
            .call_method(
                &activity,
                jni_str!("getNoBackupFilesDir"),
                jni_sig!("()Ljava/io/File;"),
                &[],
            )
            .and_then(|value| value.l())
            .map_err(|error| error.to_string())?;
        let name = env
            .call_method(
                &directory,
                jni_str!("getAbsolutePath"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )
            .and_then(|value| value.l())
            .map_err(|error| error.to_string())?;
        Ok(std::path::PathBuf::from(get_string(env, &name)).join("boardcraft-server-url"))
    })
    .ok()
}

/// The last Boardcraft server chosen on the sign-in screen. Plain text is
/// sufficient: a server URL is not a secret and is already visible above.
pub fn stored_server() -> Option<ServerAddress> {
    let path = storage_file()?;
    let value = std::fs::read_to_string(path).ok()?;
    ServerAddress::parse_input(value.trim()).ok()
}

pub fn remember_server(address: ServerAddress) {
    if let Some(path) = storage_file() {
        let _ = std::fs::write(path, address.origin());
    }
}

#[derive(Clone, Copy)]
pub struct Connection {
    /// None is the explicit browse action, never an inferred missing UUID.
    pub board: Option<Uuid>,
    pub address: ServerAddress,
}

/// No arguments browse the persistent development server at loopback:5085, or
/// the build-configured `BOARDCRAFT_ANDROID_SERVER` IPv4 address. Malformed
/// configuration or arguments fail closed. An explicit `host` or `server` extra
/// selects a numeric IPv4 listener; without one the port keeps its existing
/// loopback meaning.
pub fn launch_connection() -> Result<Option<Connection>, String> {
    let stored = stored_server();
    with_env(|env| {
        let activity = activity(env)?;
        let args = (|| -> jni::errors::Result<_> {
            let intent = env
                .call_method(
                    &activity,
                    jni_str!("getIntent"),
                    jni_sig!("()Landroid/content/Intent;"),
                    &[],
                )?
                .l()?;
            let board = env.new_string("board")?;
            let port = env.new_string("port")?;
            let host_key = env.new_string("host")?;
            let server_key = env.new_string("server")?;
            let mut has = |key| {
                env.call_method(
                    &intent,
                    jni_str!("hasExtra"),
                    jni_sig!("(Ljava/lang/String;)Z"),
                    &[JValue::Object(key)],
                )?
                .z()
            };
            let has_board = has(&board)?;
            let has_port = has(&port)?;
            let has_host = has(&host_key)? || has(&server_key)?;
            let action = env
                .call_method(
                    &intent,
                    jni_str!("getAction"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let browse =
                !action.is_null() && get_string(env, &action) == "com.mjc.boardcraft.BROWSE";
            if !browse && !has_board && !has_port && !has_host {
                return Ok(None);
            }
            let id = env
                .call_method(
                    &intent,
                    jni_str!("getStringExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&board)],
                )?
                .l()?;
            let number = env
                .call_method(
                    &intent,
                    jni_str!("getIntExtra"),
                    jni_sig!("(Ljava/lang/String;I)I"),
                    &[JValue::Object(&port), JValue::Int(0)],
                )?
                .i()?;
            let host = env
                .call_method(
                    &intent,
                    jni_str!("getStringExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&host_key)],
                )?
                .l()?;
            let server = env
                .call_method(
                    &intent,
                    jni_str!("getStringExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&server_key)],
                )?
                .l()?;
            let host = if !host.is_null() {
                Some(get_string(env, &host))
            } else if !server.is_null() {
                Some(get_string(env, &server))
            } else {
                None
            };
            Ok(Some((
                browse,
                has_board,
                (!id.is_null()).then(|| get_string(env, &id)),
                number,
                host,
            )))
        })()
        .map_err(|err| {
            env.exception_clear();
            err.to_string()
        })?;
        let Some((browse, has_board, id, number, host)) = args else {
            let fallback = stored.unwrap_or_else(|| ServerAddress::loopback(5085));
            return match option_env!("BOARDCRAFT_ANDROID_SERVER") {
                Some(configured) => {
                    let address = configured
                        .parse::<SocketAddrV4>()
                        .map_err(|_| "Invalid configured server".to_owned())?;
                    let address = ServerAddress::new(*address.ip(), address.port())
                        .map_err(|_| "Invalid configured server".to_owned())?;
                    Ok(Some(Connection {
                        board: None,
                        address,
                    }))
                }
                None => Ok(Some(Connection {
                    board: None,
                    address: fallback,
                })),
            };
        };
        let board = match (browse, has_board) {
            (true, false) => None,
            (false, true) => Some(
                id.and_then(|s| Uuid::parse_str(&s).ok())
                    .filter(|id| !id.is_nil())
                    .ok_or("Invalid board")?,
            ),
            _ => return Err("Invalid destination".into()),
        };
        let port = u16::try_from(number)
            .ok()
            .filter(|n| *n != 0)
            .ok_or("Invalid port")?;
        let address = match host.filter(|host| !host.is_empty()) {
            Some(host) => {
                let host = host
                    .parse::<Ipv4Addr>()
                    .map_err(|_| "Invalid host".to_owned())?;
                ServerAddress::new(host, port).map_err(|_| "Invalid server".to_owned())?
            }
            None => ServerAddress::loopback(port),
        };
        Ok(Some(Connection { board, address }))
    })
}
