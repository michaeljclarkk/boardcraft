//! One local socket per desktop process under the user's private application directory.
//! The protocol accepts only CLI arguments. Authentication stays in mounted windows.
use super::{Action, Command, Mounted};
use boardcraft_client::{EditClient, MAXIMUM_FILE_BYTES};
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::Shutdown,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use uds_windows::{UnixListener, UnixStream};

static WINDOWS: Mutex<Vec<Weak<Mounted>>> = Mutex::new(Vec::new());

pub fn mount(client: &EditClient) -> Arc<Mounted> {
    let account = Arc::new(Mounted::new(client.clone()));
    let mut windows = WINDOWS.lock().unwrap();
    windows.retain(|w| w.strong_count() > 0);
    windows.push(Arc::downgrade(&account));
    account
}

fn active(single_window: bool) -> Result<Arc<Mounted>, String> {
    let windows = WINDOWS.lock().unwrap();
    let mut mounted = windows.iter().filter_map(Weak::upgrade);
    let client = mounted
        .next()
        .ok_or("Sign in to the Boardcraft desktop first.")?;
    if single_window && mounted.clone().next().is_some() {
        return Err("Keep one Boardcraft window open for screenshots.".into());
    }
    if mounted.any(|other| !client.client.same_session(&other.client)) {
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

// One bounded JSON line, followed only for file transfers by raw bytes.
// Only the caller opens local paths. The desktop receives an upload basename.
const MAX_ARGS: u64 = 256 * 1024;
const MAX_REPLY: u64 = 32 * 1024 * 1024;

fn header(reader: &mut impl BufRead, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_until(b'\n', &mut bytes)?;
    if bytes.len() as u64 > limit || bytes.pop() != Some(b'\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

fn serve(mut stream: UnixStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(&mut stream);
    let args: Vec<String> = serde_json::from_slice(&header(&mut reader, MAX_ARGS)?)?;
    let mut content = Vec::new();
    let reply = (|| -> Result<Value, String> {
        let command = super::parse(&args)?;
        let client = active(matches!(command, Command::Screenshot(..)))?;
        if matches!(command, Command::Item(_, _, Action::Upload(_))) {
            let mut length = [0; 8];
            reader
                .read_exact(&mut length)
                .map_err(|_| "Missing file length.")?;
            let length = u64::from_le_bytes(length);
            if length == 0 || length > MAXIMUM_FILE_BYTES {
                return Err("Invalid file size.".into());
            }
            reader
                .take(length)
                .read_to_end(&mut content)
                .map_err(|_| "Upload interrupted.")?;
            if content.len() as u64 != length {
                return Err("Upload interrupted.".into());
            }
        }
        super::execute(&client, command, &mut content)
    })();
    let mut response = serde_json::to_vec(&reply)?;
    if response.len() as u64 >= MAX_REPLY {
        response = serde_json::to_vec(&Result::<Value, _>::Err(
            "Response too large. Request fewer fields or rows.",
        ))?;
        content.clear();
    }
    response.push(b'\n');
    stream.write_all(&response)?;
    if reply.is_ok() {
        stream.write_all(&content)?;
    }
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

pub(super) fn request(args: &[String], command: &Command<'_>) -> Result<Value, String> {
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
    let mut words = args.to_vec();
    let mut upload = None;
    let mut destination = None;
    match command {
        Command::Item(_, _, Action::Upload(path)) => {
            let path = std::path::Path::new(path);
            let file = fs::File::open(path).map_err(|e| format!("Cannot open upload: {e}"))?;
            let metadata = file.metadata().map_err(|e| e.to_string())?;
            if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAXIMUM_FILE_BYTES {
                return Err(format!(
                    "Choose a nonempty file up to {MAXIMUM_FILE_BYTES} bytes."
                ));
            }
            words[3] = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Invalid file name.")?
                .into();
            upload = Some((file, metadata.len()));
        }
        Command::Screenshot(path, _) => {
            destination = Some(*path);
            words[1] = "-".into();
        }
        Command::Item(_, _, Action::Download(_, path)) => {
            destination = Some(*path);
            words[4] = "-".into();
        }
        _ => {}
    }
    let mut request = serde_json::to_vec(&words).map_err(|e| e.to_string())?;
    request.push(b'\n');
    if request.len() as u64 > MAX_ARGS {
        return Err("Command exceeds 256 KiB.".into());
    }
    let exchange = || -> io::Result<Result<Value, String>> {
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(&request)?;
        if let Some((file, len)) = upload {
            stream.write_all(&len.to_le_bytes())?;
            if io::copy(&mut file.take(len), &mut stream)? != len {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        stream.shutdown(Shutdown::Write)?;
        let mut reader = BufReader::new(stream);
        let reply: Result<Value, String> =
            serde_json::from_slice(&header(&mut reader, MAX_REPLY)?)?;
        if let (Some(path), Ok(data)) = (destination, &reply) {
            let size = data["size"]
                .as_u64()
                .filter(|n| *n <= MAXIMUM_FILE_BYTES)
                .ok_or(io::ErrorKind::InvalidData)?;
            let mut file = match fs::File::create_new(path) {
                Ok(file) => file,
                Err(e) => return Ok(Err(format!("Cannot create download: {e}"))),
            };
            if !matches!(io::copy(&mut reader.take(size),&mut file),Ok(n) if n==size)
                || file.flush().is_err()
            {
                drop(file);
                let _ = fs::remove_file(path);
                return Ok(Err("Download interrupted.".into()));
            }
        }
        Ok(reply)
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
        assert!(active(false).is_err());
        let client = EditClient::new(5085);
        let main = mount(&client);
        let second = mount(&client);
        assert!(active(false).unwrap().client.same_session(&client));
        assert!(active(true).is_err());
        let other = mount(&EditClient::new(5086));
        assert!(active(false).is_err());
        drop(other);
        drop(main);
        assert!(active(false).is_ok());
        drop(second);
        assert!(active(false).is_err());
    }
}
