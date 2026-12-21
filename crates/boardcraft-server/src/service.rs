use super::{Config, DotEnv, Host, NoTls, deliver};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    env,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};

const NAME: &str = "Boardcraft";
type Error = Box<dyn std::error::Error>;

define_windows_service!(entry, service_main);

pub fn dispatch() -> Result<(), String> {
    service_dispatcher::start(NAME, entry).map_err(|e| e.to_string())
}

fn service_main(_: Vec<OsString>) {
    let Some(data) = env::var_os("ProgramData") else {
        return;
    };
    let root = PathBuf::from(data).join("Boardcraft");
    if let Err(error) = run(&root) {
        let _ = fs::write(root.join("startup-error.txt"), error.to_string());
    }
}

fn run(root: &Path) -> Result<(), Error> {
    let (tx, rx) = mpsc::channel();
    let status = service_control_handler::register(NAME, move |control| {
        match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = tx.send(());
            }
            ServiceControl::Interrogate => (),
            _ => return ServiceControlHandlerResult::NotImplemented,
        }
        ServiceControlHandlerResult::NoError
    })?;
    let report = |state, code| {
        let pending = matches!(
            state,
            ServiceState::StartPending | ServiceState::StopPending
        );
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: u32::from(pending),
            wait_hint: if pending {
                Duration::from_secs(60)
            } else {
                Duration::ZERO
            },
            process_id: None,
        })
    };
    report(ServiceState::StartPending, 0)?;
    let result = (|| -> Result<(), Error> {
        env::set_current_dir(root)?;
        let home = env::current_exe()?
            .parent()
            .ok_or("missing install folder")?
            .to_owned();
        let settings = DotEnv::load().0;
        let bind = settings
            .get("BOARDCRAFT_BIND")
            .map_or(super::DEFAULT_BIND, String::as_str);
        let key = match settings.get("BOARDCRAFT_API_KEY_PROTECTION") {
            Some(key) => key.clone(),
            None => secret(root, "protection.key", &STANDARD)?,
        };
        boardcraft_server::configure_protection(&key)?;
        let mut local = None;
        let config = if let Some(url) = settings.get("BOARDCRAFT_DATABASE_URL") {
            url.parse::<Config>().map_err(|_| "invalid database URL")?
        } else {
            let (cluster, config) = start_postgres(&home, root, 55439)?;
            local = Some(cluster);
            config
        };
        let host =
            Host::start_application(&config, bind.parse()?, &home.join("web"), |password| {
                deliver("admin", password, Some(&root.join("first-login.txt")))
            })?;
        let _ = fs::remove_file(root.join("startup-error.txt"));
        report(ServiceState::Running, 0)?;
        rx.recv()?;
        report(ServiceState::StopPending, 0)?;
        drop(host);
        drop(local);
        Ok(())
    })();
    report(ServiceState::Stopped, if result.is_ok() { 0 } else { 1066 })?;
    result
}

// The MSI restricts this directory to the service, SYSTEM and administrators.
fn secret(
    root: &Path,
    name: &str,
    encoding: &base64::engine::GeneralPurpose,
) -> Result<String, Error> {
    let path = root.join(name);
    if path.try_exists()? {
        let value = fs::read_to_string(path)?;
        if encoding.decode(&value)?.len() != 32 {
            return Err("invalid workspace secret".into());
        }
        return Ok(value);
    }
    if root.join("data/PG_VERSION").try_exists()? {
        return Err(format!("restore missing {name} from backup").into());
    }
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "random generation failed")?;
    let value = encoding.encode(bytes);
    let mut file = fs::File::create_new(path)?;
    file.write_all(value.as_bytes())?;
    file.sync_all()?;
    Ok(value)
}

struct Cluster(Command);

impl Drop for Cluster {
    fn drop(&mut self) {
        let _ = self.0.args(["-m", "fast", "-w", "stop"]).output();
    }
}

fn start_postgres(home: &Path, root: &Path, port: u16) -> Result<(Cluster, Config), Error> {
    let data = root.join("data");
    let admin = secret(root, "postgres.key", &URL_SAFE_NO_PAD)?;
    let password = secret(root, "boardcraft.key", &URL_SAFE_NO_PAD)?;
    let command = |exe: &str| {
        let mut cmd = Command::new(home.join("pgsql/bin").join(exe));
        cmd.arg("-D").arg(&data).current_dir(root);
        for (key, _) in env::vars_os() {
            if key.to_string_lossy().to_ascii_uppercase().starts_with("PG") {
                cmd.env_remove(key);
            }
        }
        cmd
    };
    if !data.join("PG_VERSION").try_exists()? {
        let init = command("initdb.exe")
            .args(["-U", "postgres", "--pwfile"])
            .arg(root.join("postgres.key"))
            .args(["-A", "scram-sha-256", "-E", "UTF8", "--locale=C"])
            .output()?;
        if !init.status.success() {
            return Err(String::from_utf8_lossy(&init.stderr).into_owned().into());
        }
    }
    // A background postmaster can inherit pg_ctl's handles. Never wait for
    // EOF on a pipe that stays open for the lifetime of the database.
    let mut guard = None;
    match command("pg_ctl.exe").arg("status").output()?.status.code() {
        // After an interrupted service process, verify the surviving database
        // before taking responsibility for its shutdown.
        Some(0) => (),
        Some(3) => {
            let start = command("pg_ctl.exe")
                .arg("-l")
                .arg(root.join("postgres.log"))
                .arg("-o")
                .arg(format!("-h 127.0.0.1 -p {port}"))
                .args(["-w", "start"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            if !start.success() {
                return Err("PostgreSQL startup failed, check postgres.log".into());
            }
            guard = Some(Cluster(command("pg_ctl.exe")));
        }
        _ => return Err("cannot determine PostgreSQL cluster status".into()),
    }
    let mut config = Config::new();
    config
        .host("127.0.0.1")
        .port(port)
        .user("postgres")
        .password(admin)
        .dbname("postgres");
    let mut db = config.connect(NoTls)?;
    let actual: String = db.query_one("SHOW data_directory", &[])?.get(0);
    if Path::new(&actual).canonicalize()? != data.canonicalize()? {
        return Err("wrong database instance".into());
    }
    let guard = guard.unwrap_or_else(|| Cluster(command("pg_ctl.exe")));
    // Passwords contain only URL-safe base64 characters.
    if db
        .query_opt("SELECT 1 FROM pg_roles WHERE rolname='boardcraft'", &[])?
        .is_none()
    {
        db.batch_execute(&format!(
            "CREATE ROLE boardcraft LOGIN PASSWORD '{password}'"
        ))?;
    }
    if db
        .query_opt("SELECT 1 FROM pg_database WHERE datname='boardcraft'", &[])?
        .is_none()
    {
        db.batch_execute("CREATE DATABASE boardcraft OWNER boardcraft")?;
    }
    config
        .user("boardcraft")
        .password(password)
        .dbname("boardcraft");
    Ok((guard, config))
}

#[test]
#[ignore = "requires the staged MSI server files in BOARDCRAFT_STAGE"]
fn fresh_workspace_and_restart() {
    let home = PathBuf::from(env::var_os("BOARDCRAFT_STAGE").unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut deliveries = 0;
    for _ in 0..2 {
        let (_cluster, config) = start_postgres(&home, tmp.path(), port).unwrap();
        let mut db = config.connect(NoTls).unwrap();
        let privilege: String = db.query_one("SHOW is_superuser", &[]).unwrap().get(0);
        assert_eq!(privilege, "off");
        let _host = Host::start_application(
            &config,
            "127.0.0.1:0".parse().unwrap(),
            &home.join("web"),
            |password| {
                deliveries += 1;
                deliver("admin", password, Some(&tmp.path().join("first-login.txt")))
            },
        )
        .unwrap();
    }
    assert_eq!(deliveries, 1);
    tmp.close().unwrap();
}
