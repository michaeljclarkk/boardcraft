//! One local socket per desktop process under the user's private application directory.
//! The protocol accepts only CLI arguments. Authentication stays in mounted windows.
use boardcraft_client::EditClient;
use serde_json::Value;
use std::{
    fs,
    io::{self, Read, Write},
    net::Shutdown,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use uds_windows::{UnixListener, UnixStream};

static WINDOWS: Mutex<Vec<Weak<EditClient>>> = Mutex::new(Vec::new());

pub fn mount(client: &EditClient) -> Arc<EditClient> {
    let account = Arc::new(client.clone());
    let mut windows = WINDOWS.lock().unwrap();
    windows.retain(|w| w.strong_count() > 0);
    windows.push(Arc::downgrade(&account));
    account
}

fn active() -> Result<Arc<EditClient>, String> {
    let windows = WINDOWS.lock().unwrap();
    let mut mounted = windows.iter().filter_map(Weak::upgrade);
    let client = mounted
        .next()
        .ok_or("Sign in to the Boardcraft desktop first.")?;
    if mounted.any(|other| !client.same_session(&other)) {
        return Err(
            "Multiple sessions are open. Close the other session before running commands.".into(),
        );
    }
    Ok(client)
}

fn directory() -> io::Result<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(root)
        .join(boardcraft_ui::DATA_DIRECTORY)
        .join("cli"))
}

fn serve(mut stream: UnixStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut bytes = Vec::new();
    (&mut stream).take(256 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > 256 * 1024 {
        return Ok(());
    }
    let reply = serde_json::from_slice::<Vec<String>>(&bytes)
        .map_err(|_| "Invalid arguments.".to_owned())
        .and_then(|args| super::execute(active()?.as_ref(), &args));
    stream.write_all(&serde_json::to_vec(&reply)?)?;
    stream.shutdown(Shutdown::Write)
}

pub fn start() -> io::Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.sock", std::process::id()));
    // A recycled process ID can leave an unbound socket after an abrupt exit.
    if path.try_exists()? {
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::thread::Builder::new()
        .name("desktop-cli".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = serve(stream);
            }
        })?;
    Ok(())
}

pub fn request(args: &[String]) -> Result<Value, String> {
    const OFFLINE: &str = "Open Boardcraft desktop and sign in before running commands.";
    let mut connected = None;
    for entry in fs::read_dir(directory().map_err(|_| OFFLINE)?).map_err(|_| OFFLINE)? {
        let path = entry.map_err(|_| OFFLINE)?.path();
        if path.extension().is_none_or(|v| v != "sock")
            || path
                .file_stem()
                .and_then(|v| v.to_str()?.parse::<u32>().ok())
                .is_none()
        {
            continue;
        }
        match UnixStream::connect(&path) {
            Ok(stream) => {
                if connected.is_some() {
                    return Err("Multiple Boardcraft instances are running. Keep one open.".into());
                }
                connected = Some(stream)
            }
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                let _ = fs::remove_file(path);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let mut stream = connected.ok_or(OFFLINE)?;
    let exchange = || -> io::Result<Result<Value, String>> {
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(&serde_json::to_vec(args)?)?;
        stream.shutdown(Shutdown::Write)?;
        let mut reply = Vec::new();
        stream.take(32 * 1024 * 1024).read_to_end(&mut reply)?;
        Ok(serde_json::from_slice(&reply)?)
    };
    exchange().map_err(|e| {
        format!("Desktop communication failed ({e}). Check for saved changes before retrying.")
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_windows_with_one_session_can_serve_commands() {
        assert!(active().is_err());
        let client = EditClient::new(5085);
        let main = mount(&client);
        let second = mount(&client);
        assert!(active().unwrap().same_session(&client));
        let other = mount(&EditClient::new(5086));
        assert!(active().is_err());
        drop(other);
        drop(main);
        assert!(active().is_ok());
        drop(second);
        assert!(active().is_err());
    }
}
