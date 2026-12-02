//! One listener must accept both the browser session and native bearer login.
#[allow(dead_code)]
#[path = "fixture/mod.rs"]
mod fixture;

use boardcraft_account::Role;
use boardcraft_board::{Board, BoardId, ItemId, store};
use boardcraft_mobile_edit_client::{EditClient, EditError, QuickSearchKind, SaveProfileTitle};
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
    let mut review = Board::new(board_id);
    review
        .add_item(ItemId::new(fixture::FIRST).unwrap(), "Review")
        .unwrap();
    review
        .add_item(ItemId::new(fixture::SECOND).unwrap(), "Review artwork")
        .unwrap();
    store::create_board(&mut db, &review).unwrap();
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

    let client = EditClient::with_bearer(host.port, &token).unwrap();
    let initial = client.personal_profile().unwrap();
    assert_eq!(initial.revision, 0);
    let save = json!({
        "query": "mutation($input:String!) { saveProfileTitle(input:$input) { revision title } }",
        "variables": { "input": json!({"expected_revision":0,"title":"  Reviewer  "}).to_string() }
    })
    .to_string();
    let accepted = send(host.port, "POST", "/web/api/graphql", &web_fields, &save);
    let accepted: Value = serde_json::from_str(&accepted.body).unwrap();
    assert_eq!(
        accepted["data"]["saveProfileTitle"],
        json!({"revision":1,"title":"Reviewer"})
    );
    assert_eq!(
        client.save_profile_title(&SaveProfileTitle {
            expected_revision: initial.revision,
            title: "Stale draft".into(),
        }),
        Err(EditError::Conflict)
    );
    let current = client.personal_profile().unwrap();
    assert_eq!(current.title.as_deref(), Some("Reviewer"));
    assert_eq!(current.revision, 1);

    let page = client.quick_search(" REVIEW ", 0).unwrap();
    assert_eq!(page.total, 4);
    assert_eq!(
        page.rows.iter().map(|row| row.kind).collect::<Vec<_>>(),
        [
            QuickSearchKind::Board,
            QuickSearchKind::Item,
            QuickSearchKind::Workspace,
            QuickSearchKind::Item,
        ]
    );
    assert_eq!(page.rows[1].id, fixture::FIRST);
    assert!(client.quick_search("", 0).unwrap().recents.is_empty());
    client
        .record_quick_search_visit(QuickSearchKind::Item, fixture::FIRST, "Review")
        .unwrap();
    let recent = client.quick_search("", 0).unwrap();
    assert_eq!(recent.recents, ["Review"]);
    assert_eq!(recent.rows[0].id, fixture::FIRST);
    db.execute(
        "UPDATE board_policies SET active=false WHERE board_id=$1",
        &[&board],
    )
    .unwrap();
    let page = client.quick_search("Review", 0).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.rows[0].kind, QuickSearchKind::Workspace);
    assert!(client.quick_search("", 0).unwrap().rows.is_empty());
    assert_eq!(
        client.record_quick_search_visit(QuickSearchKind::Item, fixture::FIRST, "Private item"),
        Err(EditError::Missing)
    );

    db.execute(
        "UPDATE board_policies SET active=true WHERE board_id=$1",
        &[&board],
    )
    .unwrap();
    let member = fixture::seed_account_on(&mut db, "workspace-member", "test", Role::Member);
    db.execute(
        "INSERT INTO workspace_members(workspace_id,account_id) VALUES ($1,$2)",
        &[&workspace, &member],
    )
    .unwrap();
    let member_login = send(
        host.port,
        "POST",
        "/session",
        &[],
        &json!({"identifier":"workspace-member","password":"test"}).to_string(),
    );
    let member_token: String = serde_json::from_str(&member_login.body).unwrap();
    let member_client = EditClient::with_bearer(host.port, &member_token).unwrap();
    let member_page = member_client.quick_search("Review", 0).unwrap();
    assert_eq!(member_page.total, 1);
    assert_eq!(member_page.rows[0].id, workspace);
    assert!(
        member_client
            .quick_search("", 0)
            .unwrap()
            .recents
            .is_empty()
    );
    assert_eq!(member_client.personal_profile().unwrap().title, None);
}
