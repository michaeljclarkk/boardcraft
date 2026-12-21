#[cfg(windows)]
mod service;

use std::{
    collections::HashMap,
    net::SocketAddrV4,
    path::{Path, PathBuf},
};

use boardcraft_server::Host;
use postgres::{Config, NoTls};
use std::io::{IsTerminal, Write};

const DEFAULT_BIND: &str = "127.0.0.1:5085";
const DEFAULT_WEB: &str = "crates/web/dist";

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        #[cfg(windows)]
        [command] if command == "service" => service::dispatch(),
        [] => usage(),
        [flag] if flag == "--help" || flag == "-h" => {
            print_usage();
            Ok(())
        }
        #[cfg(windows)]
        [command] if command == "finish-setup" => service::open_setup(),
        #[cfg(windows)]
        [command, digest] if command == "authorize-setup" => service::authorize(digest),
        [command, rest @ ..] if command == "serve" => run(rest, Action::Serve),
        [command, rest @ ..] if command == "setup-link" => run(rest, Action::SetupLink),
        [command, login, rest @ ..] if command == "reset-password" => {
            run(rest, Action::Reset(login))
        }
        _ => usage(),
    }
}

fn usage() -> Result<(), String> {
    print_usage();
    Err("missing command".into())
}

fn print_usage() {
    eprintln!(
        "Boardcraft server {}\nUsage:\n  boardcraft-server serve [--database URL] [--bind IP:PORT] [--web DIR] [--credentials-file PATH]\n  boardcraft-server setup-link [--database URL] [--bind IP:PORT] [--credentials-file PATH]\n  boardcraft-server reset-password USERNAME [--database URL] [--credentials-file PATH]",
        env!("CARGO_PKG_VERSION")
    );
}

/// The ignored `.env` in the working directory supplies local connection settings.
/// Process environment wins so an operator can override a value for one run.
struct DotEnv(HashMap<String, String>);

impl DotEnv {
    fn load() -> Self {
        let mut values = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(".env") {
            for line in text.lines() {
                let line = line.trim().trim_start_matches('\u{feff}');
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let line = line.strip_prefix("export ").unwrap_or(line);
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim();
                if key.is_empty() {
                    continue;
                }
                let value = value.trim();
                let value = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                    .unwrap_or(value);
                values.insert(key.to_owned(), value.to_owned());
            }
        }
        Self(values)
    }

    fn setting(&self, key: &str) -> Option<String> {
        std::env::var(key)
            .ok()
            .or_else(|| self.0.get(key).cloned())
            .filter(|value| !value.is_empty())
    }
}

enum Action<'a> {
    Serve,
    SetupLink,
    Reset(&'a str),
}

fn run(args: &[String], action: Action<'_>) -> Result<(), String> {
    let env = DotEnv::load();
    if let Some(key) = env.setting("BOARDCRAFT_API_KEY_PROTECTION") {
        boardcraft_server::configure_protection(&key)?;
    }
    let mut database = None;
    let mut bind = DEFAULT_BIND
        .parse::<SocketAddrV4>()
        .expect("default listener");
    let mut web = None;
    let mut file = None;
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let value = iter
            .next()
            .ok_or_else(|| format!("missing value for {flag}"))?;
        match flag.as_str() {
            "--database" => database = Some(value.clone()),
            "--bind" => {
                bind = value
                    .parse::<SocketAddrV4>()
                    .map_err(|_| format!("invalid numeric IPv4 listener: {value}"))?
            }
            "--web" => web = Some(PathBuf::from(value)),
            "--credentials-file" => file = Some(PathBuf::from(value)),
            _ => return Err(format!("unknown option: {flag}")),
        }
    }
    let database = database
        .or_else(|| env.setting("BOARDCRAFT_DATABASE_URL"))
        .ok_or("set --database or BOARDCRAFT_DATABASE_URL")?;
    let config: Config = database
        .parse()
        .map_err(|_| "invalid database configuration".to_owned())?;
    let web = web.unwrap_or_else(|| PathBuf::from(DEFAULT_WEB));
    if let Some(path) = &file {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = parent
            .canonicalize()
            .map_err(|_| "credentials directory unavailable")?;
        if web
            .canonicalize()
            .is_ok_and(|assets| directory.starts_with(assets))
        {
            return Err("credentials must be outside the web directory".into());
        }
    }
    if let Action::Reset(login) = action {
        let mut db = config
            .connect(NoTls)
            .map_err(|_| "database connection failed")?;
        let mut tx = db
            .transaction()
            .map_err(|_| "cannot start password reset")?;
        let password = Host::random_password()?;
        boardcraft_account::reset_owner(&mut tx, login, &password)
            .map_err(|_| "cannot reset active owner")?;
        deliver(Some(login), &password, file.as_deref())?;
        tx.commit().map_err(|_| "password reset commit failed")?;
        return Ok(());
    }

    let link = |secret: &str| {
        let mut address = bind;
        if address.ip().is_unspecified() {
            address.set_ip(std::net::Ipv4Addr::LOCALHOST);
        }
        deliver(
            None,
            &format!("http://{address}/web/#setup={secret}"),
            file.as_deref(),
        )
    };
    if matches!(action, Action::SetupLink) {
        let secret = Host::random_password()?;
        if !Host::authorize_setup(&config, &Host::setup_digest(&secret), || link(&secret))? {
            return Err("workspace setup is already complete".into());
        }
        return Ok(());
    }
    let _host = Host::start_application(&config, bind, &web, |secret| {
        if file.is_none() && !std::io::stdout().is_terminal() {
            println!("Setup pending. Run boardcraft-server setup-link in a private terminal.");
            return Ok(());
        }
        link(secret)
    })?;
    println!("Boardcraft server {}", env!("CARGO_PKG_VERSION"));
    println!("  browser  http://{bind}/");
    println!("  native   {bind}");
    println!("Press Ctrl+C to stop.");
    loop {
        std::thread::park();
    }
}

fn deliver(login: Option<&str>, value: &str, path: Option<&Path>) -> Result<(), String> {
    if let Some(path) = path {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(
            |_| "cannot create credentials file; supply a new path in a private directory",
        )?;
        writeln!(file, "{value}")
            .and_then(|_| file.sync_all())
            .map_err(|_| "cannot write credentials file")?;
        println!(
            "Private credentials written to {}. Delete the file after use.",
            path.display()
        );
    } else {
        let mut console = std::io::stdout().lock();
        if !console.is_terminal() {
            return Err(
                "use an interactive terminal or --credentials-file PATH in a private directory"
                    .into(),
            );
        }
        match login {
            Some(login) => writeln!(console, "Username: {login}\nTemporary password: {value}"),
            None => writeln!(
                console,
                "Open this private setup link within 15 minutes:\n{value}"
            ),
        }
        .and_then(|_| console.flush())
        .map_err(|_| "cannot display credentials")?;
    }
    Ok(())
}
