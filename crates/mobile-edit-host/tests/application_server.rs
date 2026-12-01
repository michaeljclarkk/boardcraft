//! One listener must accept both the browser session and native bearer login.
#[allow(dead_code)]
#[path = "fixture/mod.rs"]
mod fixture;

use boardcraft_account::Role;
use boardcraft_board::{Board, BoardId, store};
use boardcraft_mobile_edit_host::Host;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    time::Duration,
};
use uuid::Uuid;

struct Reply {
    status: u16,
    body: String,
    cookie: Option<String>,
}

fn send(port: u16, method: &str, path: &str, fields: &[(&str, &str)], body: &str) -> Reply {
    let authority = format!("127.0.0.1:{port}");
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: {authority}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    )
    .unwrap();
    for (name, value) in fields {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    write!(stream, "\r\n{body}").unwrap();
    let mut response = String::new();
    stream
        .take(256 * 1024)
        .read_to_string(&mut response)
        .unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let cookie = head.lines().find_map(|line| {
        line.split_once(':')
            .filter(|(name, _)| name.eq_ignore_ascii_case("Set-Cookie"))
            .map(|(_, value)| value.trim().to_owned())
    });
    Reply {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: body.to_owned(),
        cookie,
    }
}

#[test]
fn one_server_accepts_browser_and_native_logins_for_the_same_board() {
    let dist = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        (
            "index.html",
            b"<!doctype html><title>Review</title>".as_slice(),
        ),
        ("shell.js", b"".as_slice()),
        ("shell_bg.wasm", b"\0asm\x01\0\0\0".as_slice()),
    ] {
        std::fs::write(dist.path().join(name), bytes).unwrap();
    }

    let schema = fixture::Schema::new();
    let board = Uuid::new_v4();
    let board_id = BoardId::new(board).unwrap();
    let workspace = Uuid::new_v4();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let owner = fixture::seed_account_on(&mut db, "admin", "admin", Role::Owner);
    store::create_board(&mut db, &Board::new(board_id)).unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Review',0,true,false)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) VALUES ($1,$2,'Review',0,'private',$3,true)",
        &[&board, &workspace, &owner],
    )
    .unwrap();

    let host = Host::start_application(
        &schema.config,
        board_id,
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        dist.path(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");

    let root = send(host.port, "GET", "/", &[], "");
    assert_eq!(root.status, 302);

    let web_login = send(
        host.port,
        "POST",
        "/web/api/session",
        &[("Origin", origin.as_str()), ("Boardcraft-Web", "login")],
        &json!({"identifier": "admin", "password": "admin"}).to_string(),
    );
    assert_eq!(web_login.status, 200);
    let binding: String = serde_json::from_str(&web_login.body).unwrap();
    let cookie = web_login
        .cookie
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let web_fields = [
        ("Origin", origin.as_str()),
        ("Boardcraft-Web", binding.as_str()),
        ("Cookie", cookie.as_str()),
    ];
    let web_session = send(host.port, "GET", "/web/api/session", &web_fields, "");
    assert_eq!(web_session.status, 200);

    let native_login = send(
        host.port,
        "POST",
        "/session",
        &[],
        &json!({"identifier": "admin", "password": "admin"}).to_string(),
    );
    assert_eq!(native_login.status, 200);
    let token: String = serde_json::from_str(&native_login.body).unwrap();
    let authorization = format!("Bearer {token}");
    let native_session = send(
        host.port,
        "GET",
        "/session",
        &[("Authorization", authorization.as_str())],
        "",
    );
    assert_eq!(native_session.status, 200);

    let query = json!({
        "query": "query($id: UUID!) { board(boardId: $id) { board { id name } items { name } } }",
        "variables": {"id": board}
    })
    .to_string();
    let web_read = send(host.port, "POST", "/web/api/graphql", &web_fields, &query);
    assert_eq!(web_read.status, 200);
    let web_read: Value = serde_json::from_str(&web_read.body).unwrap();
    assert!(web_read["errors"].is_null(), "web read: {web_read}");
    assert_eq!(web_read["data"]["board"]["board"]["id"], board.to_string());

    let native_read = send(
        host.port,
        "POST",
        "/graphql",
        &[("Authorization", authorization.as_str())],
        &query,
    );
    assert_eq!(native_read.status, 200);
    let native_read: Value = serde_json::from_str(&native_read.body).unwrap();
    assert!(
        native_read["errors"].is_null(),
        "native read: {native_read}"
    );
    assert_eq!(
        native_read["data"]["board"]["board"]["id"],
        board.to_string()
    );
}
