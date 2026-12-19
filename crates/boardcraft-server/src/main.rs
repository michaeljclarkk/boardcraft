use std::{
    collections::HashMap,
    net::SocketAddrV4,
    path::{Path, PathBuf},
};

use boardcraft_board::{Board, BoardId, ItemId, store};
use boardcraft_server::Host;
use postgres::{Client, Config, NoTls};
use uuid::Uuid;

const DEFAULT_BIND: &str = "127.0.0.1:5085";
const DEFAULT_WEB: &str = "crates/web/dist";
const SECOND_GROUP: &str = "g-00000000-0000-0000-0000-000000000002";
const EMPTY_GROUP: &str = "g-00000000-0000-0000-0000-000000000003";

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => usage(),
        [flag] if flag == "--help" || flag == "-h" => {
            print_usage();
            Ok(())
        }
        [command, rest @ ..] if command == "serve" => serve(rest),
        [board] => legacy(board),
        _ => usage(),
    }
}

fn usage() -> Result<(), String> {
    print_usage();
    Err("missing command".into())
}

fn print_usage() {
    eprintln!(
        "Boardcraft server {}\nUsage:\n  boardcraft-server serve [--database URL] [--bind IP:PORT] [--web DIR] [--board UUID]\n  boardcraft-server <board-uuid>",
        env!("CARGO_PKG_VERSION")
    );
}

/// The ignored `.env` at the checkout root supplies the development identity.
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

fn serve(args: &[String]) -> Result<(), String> {
    let env = DotEnv::load();
    if let Some(key) = env.setting("BOARDCRAFT_API_KEY_PROTECTION") {
        boardcraft_server::configure_protection(&key)?;
    }
    let mut database = None;
    let mut bind = DEFAULT_BIND
        .parse::<SocketAddrV4>()
        .expect("default listener");
    let mut web = None;
    let mut board = None;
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
            "--board" => {
                board = Some(
                    Uuid::parse_str(value)
                        .ok()
                        .filter(|id| !id.is_nil())
                        .ok_or_else(|| format!("invalid board UUID: {value}"))?,
                )
            }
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
    let username = env
        .setting("BOARDCRAFT_ADMIN_USERNAME")
        .ok_or("set BOARDCRAFT_ADMIN_USERNAME in .env")?;
    let password = env
        .setting("BOARDCRAFT_ADMIN_PASSWORD")
        .ok_or("set BOARDCRAFT_ADMIN_PASSWORD in .env")?;
    let web = web.unwrap_or_else(default_web_directory);
    if !web.is_dir() {
        return Err(format!(
            "web bundle directory not found: {}; build crates/web/dist first",
            web.display()
        ));
    }

    Host::migrate(&config)?;
    let owner = boardcraft_account::ensure_owner(&config, &username, &password)
        .map_err(|_| "cannot ensure the development owner account".to_owned())?;
    let mut db = config
        .connect(NoTls)
        .map_err(|_| "database connection failed".to_owned())?;
    let board = ensure_review_board(&mut db, owner, board)?;
    drop(db);
    let board_id = BoardId::new(board).ok_or("invalid board identity")?;
    let _host = Host::start_application(&config, board_id, bind, &web)?;
    println!("Boardcraft server {}", env!("CARGO_PKG_VERSION"));
    println!("  browser  http://{bind}/");
    println!("  native   {bind}");
    println!("  board    {board}");
    println!("  owner    {username}");
    println!("Press Ctrl+C to stop.");
    loop {
        std::thread::park();
    }
}

fn default_web_directory() -> PathBuf {
    let relative = PathBuf::from(DEFAULT_WEB);
    if relative.is_dir() {
        return relative;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist")
}

/// Create the Review workspace and board once, then reuse them after
/// a restart. The board row is the stable identity; the seed only runs when
/// this command creates the board.
fn ensure_review_board(
    db: &mut Client,
    owner: Uuid,
    explicit: Option<Uuid>,
) -> Result<Uuid, String> {
    db.execute(
        "SELECT pg_advisory_lock(hashtext('boardcraft.development.review-board'))",
        &[],
    )
    .map_err(|_| "cannot lock the development board".to_owned())?;
    let result = ensure_review_board_locked(db, owner, explicit);
    let _ = db.execute(
        "SELECT pg_advisory_unlock(hashtext('boardcraft.development.review-board'))",
        &[],
    );
    result
}

fn ensure_review_board_locked(
    db: &mut Client,
    owner: Uuid,
    explicit: Option<Uuid>,
) -> Result<Uuid, String> {
    let workspace: Uuid = match db
        .query_opt(
            "SELECT id FROM workspaces WHERE name='Review' AND active ORDER BY position,id LIMIT 1",
            &[],
        )
        .map_err(|_| "cannot read the Review workspace".to_owned())?
    {
        Some(row) => row.get(0),
        None => {
            let id = Uuid::new_v4();
            db.execute(
                "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Review',0,true,false)",
                &[&id, &owner],
            )
            .map_err(|_| "cannot create the Review workspace".to_owned())?;
            id
        }
    };

    let existing = match explicit {
        Some(id) => db
            .query_opt(
                "SELECT board_id FROM board_policies WHERE board_id=$1",
                &[&id],
            )
            .map_err(|_| "cannot read the configured board".to_owned())?
            .map(|row| row.get::<_, Uuid>(0)),
        None => db
            .query_opt(
                "SELECT board_id FROM board_policies WHERE workspace_id=$1 AND name='Review' AND active ORDER BY position,board_id LIMIT 1",
                &[&workspace],
            )
            .map_err(|_| "cannot read the Review board".to_owned())?
            .map(|row| row.get::<_, Uuid>(0)),
    };
    if let Some(board) = existing {
        return Ok(board);
    }

    let board = explicit.unwrap_or_else(Uuid::new_v4);
    let board_id = BoardId::new(board).ok_or("invalid board identity")?;
    let already_exists = db
        .query_opt("SELECT 1 FROM boards WHERE id=$1", &[&board])
        .map_err(|_| "cannot read the board".to_owned())?
        .is_some();
    if already_exists {
        db.execute(
            "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
             SELECT $1,$2,'Review',COALESCE(MAX(position)+1,0),'private',$3,true FROM board_policies WHERE workspace_id=$2",
            &[&board, &workspace, &owner],
        )
        .map_err(|_| "cannot attach the configured board".to_owned())?;
        return Ok(board);
    }

    store::create_board(db, &Board::new(board_id))
        .map_err(|_| "cannot create the Review board".to_owned())?;
    let mut tx = db
        .transaction()
        .map_err(|_| "cannot start the Review board seed".to_owned())?;
    store::edit_group(&mut tx, board_id, "main", 1, 1, "Work", "#579bfc")
        .map_err(|_| "cannot seed the first Work group".to_owned())?;
    store::create_group(&mut tx, board_id, SECOND_GROUP, 2, "Work", "#00c875")
        .map_err(|_| "cannot seed the second Work group".to_owned())?;
    store::create_group(&mut tx, board_id, EMPTY_GROUP, 3, "Reserve", "#443322")
        .map_err(|_| "cannot seed the empty Reserve group".to_owned())?;
    for (group, id, title) in [
        ("main", Uuid::from_u128(42), "Review"),
        (SECOND_GROUP, Uuid::from_u128(17), "Review"),
        (SECOND_GROUP, Uuid::from_u128(63), "Sketch"),
    ] {
        let id = ItemId::new(id).ok_or("invalid board item identity")?;
        store::create_group_item(&mut tx, board_id, group, id, owner, title)
            .map_err(|_| "cannot seed the Review items".to_owned())?;
    }
    tx.commit()
        .map_err(|_| "cannot commit the Review board seed".to_owned())?;
    db.execute(
        "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
         SELECT $1,$2,'Review',COALESCE(MAX(position)+1,0),'private',$3,true FROM board_policies WHERE workspace_id=$2",
        &[&board, &workspace, &owner],
    )
    .map_err(|_| "cannot publish the Review board".to_owned())?;
    Ok(board)
}

fn legacy(board: &str) -> Result<(), String> {
    let board = Uuid::parse_str(board)
        .ok()
        .and_then(BoardId::new)
        .ok_or("expected a synthetic board UUID")?;
    let config: Config = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .map_err(|_| "missing disposable database URL")?
        .parse()
        .map_err(|_| "invalid database configuration")?;
    let host = Host::start(&config, board)?;
    println!(
        "Serving board {} on 127.0.0.1:{}; press Enter to stop.",
        board.as_uuid(),
        host.port
    );
    std::io::stdin()
        .read_line(&mut String::new())
        .map_err(|_| "stdin unavailable")?;
    Ok(())
}
