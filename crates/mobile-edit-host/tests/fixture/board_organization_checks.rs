use crate::{create::Case, selection::SELECTED};
use boardcraft_board::{BoardId, store};
use serde_json::{Value, json};
use uuid::Uuid;

fn request(c: &Case, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let reply = c.request(Some(&c.pair), method, path, body);
    let value = serde_json::from_str(&reply.body).unwrap_or(Value::Null);
    (reply.status, value)
}

fn board_path(board: Uuid, tail: &str) -> String {
    format!("/web/api/navigation/boards/{board}/{tail}")
}

fn state(value: &Value) -> &str {
    value["state"].as_str().unwrap_or("")
}

pub fn organization_round_trip() {
    let c = Case::new();
    let board = c.f.board;
    let mut db = c.f.connect();
    db.execute("UPDATE accounts SET role='owner' WHERE id=$1", &[&c.member])
        .unwrap();
    assert_eq!(
        db.execute(
            "UPDATE board_policies
             SET workspace_id=(SELECT workspace_id FROM board_policies WHERE board_id=$3),
                 name='Review',position=0,kind='main',creator_id=$2,active=true,
                 state='active',folder=NULL,is_template=false,created_at=now(),modified_at=now()
             WHERE board_id=$1",
            &[&board, &c.member, &SELECTED],
        )
        .unwrap(),
        1
    );
    let second = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         VALUES($1,$2,'Second',1,true,true)",
        &[&second, &c.member],
    )
    .unwrap();

    let (status, record) = request(&c, "GET", &board_path(board, "record"), &Value::Null);
    assert_eq!(status, 200);
    assert_eq!(record["name"], "Review");
    assert_eq!(state(&record), "ACTIVE");
    let mut revision = record["revision"].as_i64().unwrap();
    assert_eq!(revision, 1);

    let (status, renamed) = request(
        &c,
        "PUT",
        &board_path(board, "name"),
        &json!({"name":"Portfolio","revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(renamed["name"], "Portfolio");
    revision = renamed["revision"].as_i64().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT name FROM board_policies WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, String>(0),
        "Portfolio"
    );
    assert_eq!(
        request(
            &c,
            "PUT",
            &board_path(board, "name"),
            &json!({"name":"Stale","revision":1})
        )
        .0,
        409
    );
    assert_eq!(
        request(
            &c,
            "PUT",
            &board_path(board, "name"),
            &json!({"name":"  ","revision":revision})
        )
        .0,
        422
    );

    let copy = Uuid::new_v4();
    let (status, copied) = request(
        &c,
        "POST",
        &board_path(board, "duplicate"),
        &json!({
            "id":copy,
            "name":"Portfolio copy",
            "revision":revision,
            "content":"items",
            "template":false
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(copied["id"], json!(copy));
    assert_eq!(copied["name"], "Portfolio copy");
    assert_eq!(copied["revision"], 1);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1",
            &[&copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_groups WHERE board_id=$1",
            &[&copy]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(
        request(
            &c,
            "POST",
            &board_path(board, "duplicate"),
            &json!({
                "id":copy,
                "name":"Again",
                "revision":revision,
                "content":"items"
            })
        )
        .0,
        409
    );
    assert_eq!(
        request(
            &c,
            "POST",
            &board_path(board, "duplicate"),
            &json!({
                "id":Uuid::new_v4(),
                "name":"Updates",
                "revision":revision,
                "content":"items_and_updates"
            })
        )
        .0,
        422
    );

    let (status, folder) = request(
        &c,
        "PUT",
        &board_path(board, "folder"),
        &json!({"folder":"Planning","revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(folder["folder"], "Planning");
    revision = folder["revision"].as_i64().unwrap();

    let (status, template) = request(
        &c,
        "PUT",
        &board_path(board, "template"),
        &json!({"template":true,"revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(template["is_template"], true);
    revision = template["revision"].as_i64().unwrap();

    let (status, typed) = request(
        &c,
        "PUT",
        &board_path(board, "type"),
        &json!({"type":"private","subscriber_ids":[],"revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(typed["access_type"], "private");
    revision = typed["revision"].as_i64().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT kind FROM board_policies WHERE board_id=$1",
            &[&board]
        )
        .unwrap()
        .get::<_, String>(0),
        "private"
    );
    assert_eq!(
        request(
            &c,
            "PUT",
            &board_path(board, "type"),
            &json!({"type":"shareable","subscriber_ids":[Uuid::new_v4()],"revision":revision})
        )
        .0,
        422
    );

    let (status, moved) = request(
        &c,
        "PUT",
        &board_path(board, "workspace"),
        &json!({"workspace_id":second,"revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(moved["workspace_id"], json!(second));
    assert_eq!(moved["folder"], Value::Null);
    revision = moved["revision"].as_i64().unwrap();

    let (status, favorite) = request(
        &c,
        "PUT",
        &format!("/web/api/navigation/boards/{board}/favorite"),
        &json!({"favorite":true}),
    );
    assert_eq!(status, 200);
    assert_eq!(favorite, true);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_favorites WHERE board_id=$1 AND account_id=$2",
            &[&board, &c.member]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );

    let (status, archived) = request(
        &c,
        "PUT",
        &board_path(board, "state"),
        &json!({"state":"archived","revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(state(&archived), "ARCHIVED");
    revision = archived["revision"].as_i64().unwrap();
    let (_, listed) = request(&c, "GET", "/web/api/navigation/boards", &Value::Null);
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["id"] != json!(board))
    );
    let (status, recovered) = request(
        &c,
        "GET",
        &format!("/web/api/navigation/workspaces/{second}/archived-boards"),
        &Value::Null,
    );
    assert_eq!(status, 200);
    assert!(
        recovered
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == json!(board) && state(entry) == "ARCHIVED")
    );

    let (status, restored) = request(
        &c,
        "PUT",
        &board_path(board, "state"),
        &json!({"state":"active","revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(state(&restored), "ACTIVE");
    revision = restored["revision"].as_i64().unwrap();
    let (_, listed) = request(&c, "GET", "/web/api/navigation/boards", &Value::Null);
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == json!(board))
    );

    let (status, deleted) = request(
        &c,
        "PUT",
        &board_path(board, "state"),
        &json!({"state":"deleted","revision":revision}),
    );
    assert_eq!(status, 200);
    assert_eq!(state(&deleted), "DELETED");
    revision = deleted["revision"].as_i64().unwrap();
    let (_, recovered) = request(
        &c,
        "GET",
        &format!("/web/api/navigation/workspaces/{second}/archived-boards"),
        &Value::Null,
    );
    assert!(
        recovered
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == json!(board) && state(entry) == "DELETED")
    );
    let (status, _) = request(
        &c,
        "PUT",
        &board_path(board, "state"),
        &json!({"state":"active","revision":revision}),
    );
    assert_eq!(status, 200);
    let revision: i64 = db
        .query_one("SELECT revision FROM boards WHERE id=$1", &[&board])
        .unwrap()
        .get(0);

    // Reopen the accepted state through a fresh host and session.
    let reopened = boardcraft_mobile_edit_host::Host::start_with_navigation(
        &c.f.schema.config,
        BoardId::new(board).unwrap(),
    )
    .unwrap();
    let token = boardcraft_account::sign_in(&c.f.schema.config, "reader", &c.password).unwrap();
    let authority = format!("127.0.0.1:{}", reopened.port);
    let reply = crate::browser_transport::send(
        reopened.port,
        "GET",
        &format!("/navigation/boards/{board}/record"),
        &authority,
        &[("Authorization", &format!("Bearer {}", token.encoded()))],
        "",
    );
    assert_eq!(reply.status, 200);
    let record: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(record["name"], "Portfolio");
    assert_eq!(state(&record), "ACTIVE");

    let grouped = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active)
         VALUES($1,'g-org','Organized',10,true)",
        &[&board],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         VALUES($1,$2,'g-org','Grouped',0)",
        &[&grouped, &board],
    )
    .unwrap();
    let (status, _) = request(
        &c,
        "POST",
        &board_path(board, "groups/g-org/delete"),
        &json!({"board_revision":revision}),
    );
    assert_eq!(status, 200);
    let (status, trash) = request(
        &c,
        "GET",
        &format!("/web/api/navigation/boards/{board}/trash"),
        &Value::Null,
    );
    assert_eq!(status, 200);
    assert!(
        trash["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["id"] == "g-org" && group["deleted"] == true)
    );
    let (status, _) = request(
        &c,
        "POST",
        &board_path(board, "groups/g-org/restore"),
        &json!({"board_revision":revision + 1}),
    );
    assert_eq!(status, 200);
    let groups = store::load_groups(&mut db, BoardId::new(board).unwrap())
        .ok()
        .unwrap();
    let restored = groups.iter().find(|group| group.id == "g-org").unwrap();
    assert_eq!(
        restored
            .items
            .iter()
            .map(|item| item.id.as_uuid())
            .collect::<Vec<_>>(),
        [grouped]
    );
}
