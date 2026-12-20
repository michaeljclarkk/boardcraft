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
        [] => usage(),
        [flag] if flag == "--help" || flag == "-h" => {
            print_usage();
            Ok(())
        }
        [command, rest @ ..] if command == "serve" => run(rest, None),
        [command, login, rest @ ..] if command == "reset-password" => run(rest, Some(login)),
        _ => usage(),
    }
}

fn usage() -> Result<(), String> {
    print_usage();
    Err("missing command".into())
}

fn print_usage() {
    eprintln!(
        "Boardcraft server {}\nUsage:\n  boardcraft-server serve [--database URL] [--bind IP:PORT] [--web DIR] [--credentials-file PATH]\n  boardcraft-server reset-password USERNAME [--database URL] [--credentials-file PATH]",
        env!("CARGO_PKG_VERSION")
    );
}

/// The ignored `.env` at the checkout root supplies local connection settings.
/// Process environment wins so an operator can override a value for one run.
struct DotEnv(HashMap<String, String>);

impl DotEnv {
    fn load() -> Self {
        let mut values = HashMap::new();
        let mut candidates = vec![PathBuf::from(".env")];
        if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2) {
            candidates.push(root.join(".env"));
        }
        for path in candidates {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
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
            break;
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

fn run(args: &[String], reset: Option<&str>) -> Result<(), String> {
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
        .or_else(|| env.setting("BOARDCRAFT_TEST_DATABASE_URL"))
        .ok_or("set --database or BOARDCRAFT_DATABASE_URL")?;
    let config: Config = database
        .parse()
        .map_err(|_| "invalid database configuration".to_owned())?;
    let web = web.unwrap_or_else(default_web_directory);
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
    if let Some(login) = reset {
        let mut db = config
            .connect(NoTls)
            .map_err(|_| "database connection failed")?;
        let mut tx = db
            .transaction()
            .map_err(|_| "cannot start password reset")?;
        let password = Host::random_password()?;
        boardcraft_account::reset_owner(&mut tx, login, &password)
            .map_err(|_| "cannot reset active owner")?;
        deliver(login, &password, file.as_deref())?;
        tx.commit().map_err(|_| "password reset commit failed")?;
        return Ok(());
    }

    let _host = Host::start_application(&config, bind, &web, |password| {
        deliver("admin", password, file.as_deref())
    })?;
    println!("Boardcraft server {}", env!("CARGO_PKG_VERSION"));
    println!("  browser  http://{bind}/");
    println!("  native   {bind}");
    println!("Press Ctrl+C to stop.");
    loop {
        std::thread::park();
    }
}

fn deliver(login: &str, password: &str, path: Option<&Path>) -> Result<(), String> {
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
        writeln!(file, "{password}")
            .and_then(|_| file.sync_all())
            .map_err(|_| "cannot write credentials file")?;
        println!(
            "Password for {login} written to {}. Delete it after use.",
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
        writeln!(console,
            "Username: {login}\nPassword: {password}\nSave this temporary password. You will change it at sign-in."
        )
        .and_then(|_| console.flush())
        .map_err(|_| "cannot display credentials")?;
    }
    Ok(())
}

fn default_web_directory() -> PathBuf {
    let relative = PathBuf::from(DEFAULT_WEB);
    if relative.is_dir() {
        return relative;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist")
}
