#[path = "fixture/mod.rs"]
mod fixture;

use boardcraft_account::{Role, revoke, sign_in};
use boardcraft_board::{Board, BoardId, ItemId, store};
use boardcraft_mobile_edit_host::Host;
use fixture::{FIRST, Fixture};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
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
        .set_read_timeout(Some(Duration::from_secs(6)))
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
        .take(128 * 1024)
        .read_to_string(&mut response)
        .unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let cookie = head
        .lines()
        .find_map(|line| {
            line.split_once(':')
                .filter(|(name, _)| name.eq_ignore_ascii_case("Set-Cookie"))
        })
        .map(|(_, value)| value.trim().to_owned());
    Reply {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: body.to_owned(),
        cookie,
    }
}

fn gql(port: u16, token: Option<&str>, request: Value) -> Reply {
    let authorization = token.map(|token| format!("Bearer {token}"));
    let fields = authorization
        .as_deref()
        .map(|value| vec![("Authorization", value)])
        .unwrap_or_default();
    send(port, "POST", "/graphql", &fields, &request.to_string())
}

fn json_body(reply: &Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap()
}

#[test]
fn graphql_board_read_supports_variables_and_operation_name() {
    let f = Fixture::start();
    let login = Uuid::new_v4().to_string();
    let password = Uuid::new_v4().to_string();
    let actor = f.seed_account(&login, &password, Role::Member);
    f.set_creator(actor);
    let token = sign_in(&f.schema.config, &login, &password).unwrap();
    let body = gql(
        f.host.port,
        Some(token.encoded()),
        json!({
            "query": "query BoardRead($id: UUID!) { apiVersion board(boardId: $id) { board { id revision } items { id boardId groupId name revision } } } query ApiOnly { apiVersion }",
            "variables": {"id": f.board},
            "operationName": "BoardRead"
        }),
    );
    assert_eq!(body.status, 200);
    let body = json_body(&body);
    assert!(body["errors"].is_null());
    assert_eq!(body["data"]["apiVersion"], "boardcraft-graphql-baseline");
    assert_eq!(body["data"]["board"]["board"]["id"], f.board.to_string());
    assert_eq!(body["data"]["board"]["items"][0]["id"], FIRST.to_string());
    assert_eq!(body["data"]["board"]["items"][0]["name"], "Review");
}

#[test]
fn graphql_introspection_and_invalid_requests_are_json() {
    let f = Fixture::start();
    let actor =
        fixture::seed_account_on(&mut f.connect(), "introspection", "password", Role::Member);
    f.set_creator(actor);
    let token = sign_in(&f.schema.config, "introspection", "password").unwrap();

    let introspection = gql(
        f.host.port,
        Some(token.encoded()),
        json!({"query":"{ __schema { queryType { name } mutationType { name } subscriptionType { name } } }"}),
    );
    assert_eq!(introspection.status, 200);
    let introspection = json_body(&introspection);
    assert_eq!(
        introspection["data"]["__schema"]["queryType"]["name"],
        "Query"
    );
    assert!(introspection["data"]["__schema"]["mutationType"].is_null());
    assert!(introspection["data"]["__schema"]["subscriptionType"].is_null());

    let invalid = gql(
        f.host.port,
        Some(token.encoded()),
        json!({"query":"{ notARealField }"}),
    );
    assert_eq!(invalid.status, 200);
    assert!(json_body(&invalid)["errors"].is_array());

    let malformed = send(f.host.port, "POST", "/graphql", &[], "{not-json");
    assert_eq!(malformed.status, 400);
    assert!(malformed.body.is_empty());
}

#[test]
fn graphql_auth_access_and_existing_routes_remain_isolated() {
    let f = Fixture::start();
    let login = Uuid::new_v4().to_string();
    let password = Uuid::new_v4().to_string();
    let actor = f.seed_account(&login, &password, Role::Member);
    f.set_creator(actor);
    let token = sign_in(&f.schema.config, &login, &password).unwrap();

    let missing = gql(f.host.port, None, json!({"query":"{ apiVersion }"}));
    assert_eq!(missing.status, 401);

    let revoked = token.clone();
    revoke(&f.schema.config, &revoked).unwrap();
    let revoked_reply = gql(
        f.host.port,
        Some(revoked.encoded()),
        json!({"query":"{ apiVersion }"}),
    );
    assert_eq!(revoked_reply.status, 401);

    let fresh_login = Uuid::new_v4().to_string();
    let fresh_password = Uuid::new_v4().to_string();
    let fresh_actor = f.seed_account(&fresh_login, &fresh_password, Role::Member);
    f.connect()
        .execute(
            "UPDATE board_policies SET creator_id=$2 WHERE board_id=$1",
            &[&f.board, &fresh_actor],
        )
        .unwrap();
    let fresh = sign_in(&f.schema.config, &fresh_login, &fresh_password).unwrap();

    let denied_owner_login = Uuid::new_v4().to_string();
    let denied_owner = f.seed_account(
        &denied_owner_login,
        &Uuid::new_v4().to_string(),
        Role::Owner,
    );
    let legacy_board = Uuid::new_v4();
    let private_board = Uuid::new_v4();
    let mut db = f.connect();
    let visible_workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Visible',0,true,false)",
        &[&visible_workspace, &fresh_actor],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Visible',position=0 WHERE board_id=$1",
        &[&f.board, &visible_workspace],
    )
    .unwrap();
    for id in [legacy_board, private_board] {
        let mut board = Board::new(BoardId::new(id).unwrap());
        board
            .add_item(ItemId::new(Uuid::new_v4()).unwrap(), "Private")
            .unwrap();
        store::create_board(&mut db, &board).unwrap();
    }
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id) VALUES ($1,$2)",
        &[&legacy_board, &denied_owner],
    )
    .unwrap();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Private',0,true,false)",
        &[&workspace, &denied_owner],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) VALUES ($1,$2,'Private',0,'private',$3,true)",
        &[&private_board, &workspace, &denied_owner],
    )
    .unwrap();
    drop(db);
    let navigation =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    for denied_board in [legacy_board, private_board] {
        let denied = gql(
            navigation.port,
            Some(fresh.encoded()),
            json!({"query":"query($id: UUID!) { board(boardId: $id) { board { id } } }","variables":{"id":denied_board}}),
        );
        assert_eq!(denied.status, 200);
        let denied = json_body(&denied);
        assert_eq!(denied["data"]["board"], Value::Null);
        assert_eq!(denied["errors"][0]["extensions"]["code"], "NOT_FOUND");
    }

    let native = send(
        f.host.port,
        "GET",
        &format!("/boards/{}", f.board),
        &[("Authorization", &format!("Bearer {}", fresh.encoded()))],
        "",
    );
    assert_eq!(native.status, 200);
    assert!(
        serde_json::from_str::<Value>(&native.body)
            .unwrap()
            .is_array()
    );

    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let cross_origin = gql_with_fields(
        web.port,
        &[
            ("Authorization", &format!("Bearer {}", fresh.encoded())),
            ("Origin", &origin),
        ],
        json!({"query":"{ apiVersion }"}),
    );
    assert_eq!(cross_origin.status, 403);
    assert!(cross_origin.body.is_empty());

    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", origin.as_str()), ("Boardcraft-Web", "login")],
        &json!({"identifier": fresh_login, "password": fresh_password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let web_fields = [
        ("Origin", origin.as_str()),
        ("Boardcraft-Web", binding.as_str()),
        ("Cookie", cookie.as_str()),
    ];
    let same_origin = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &web_fields,
        &json!({
            "query":"query BoardRead($id: UUID!) { apiVersion board(boardId: $id) { board { id } items { id name } } }",
            "variables":{"id":f.board},
            "operationName":"BoardRead"
        })
        .to_string(),
    );
    assert_eq!(same_origin.status, 200);
    let same_origin = json_body(&same_origin);
    assert!(same_origin["errors"].is_null());
    assert_eq!(
        same_origin["data"]["apiVersion"],
        "boardcraft-graphql-baseline"
    );
    assert_eq!(
        same_origin["data"]["board"]["board"]["id"],
        f.board.to_string()
    );
    assert_eq!(same_origin["data"]["board"]["items"][0]["name"], "Review");

    let wrong_origin = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &[("Origin", "http://localhost"), web_fields[1], web_fields[2]],
        &json!({"query":"{ apiVersion }"}).to_string(),
    );
    assert_eq!(wrong_origin.status, 403);
    let wrong_binding = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &[
            ("Origin", origin.as_str()),
            ("Boardcraft-Web", "not-a-binding"),
            web_fields[2],
        ],
        &json!({"query":"{ apiVersion }"}).to_string(),
    );
    assert_eq!(wrong_binding.status, 401);
}

fn gql_with_fields(port: u16, fields: &[(&str, &str)], request: Value) -> Reply {
    send(port, "POST", "/graphql", fields, &request.to_string())
}
