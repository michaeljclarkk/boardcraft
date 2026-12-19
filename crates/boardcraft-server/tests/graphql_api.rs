#[path = "fixture/mod.rs"]
mod fixture;

use boardcraft_account::{Role, revoke, sign_in};
use boardcraft_board::{Board, BoardId, ItemId, store};
use boardcraft_server::Host;
use fixture::{FIRST, Fixture, SECOND};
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
        "{method} {path} HTTP/1.0\r\nHost: {authority}\r\nContent-Length: {}\r\n",
        body.len()
    )
    .unwrap();
    if !fields
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Content-Type"))
    {
        write!(stream, "Content-Type: application/json\r\n").unwrap();
    }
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

/// GraphQL payloads are typed objects, so the helper returns the selected value.
fn payload(reply: &Value, field: &str) -> Value {
    reply["data"][field].clone()
}

#[test]
fn a_blocked_page_does_not_queue_other_native_or_browser_reads() {
    let f = Fixture::start();
    let owner = f.seed_account("concurrent-reader", "password", Role::Owner);
    f.set_creator(owner);
    let mut db = f.connect();
    let second = Board::new(BoardId::new(Uuid::new_v4()).unwrap());
    store::create_board(&mut db, &second).unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id) VALUES ($1,$2)",
        &[&second.id().as_uuid(), &owner],
    )
    .unwrap();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Concurrent reads',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$1,name='Concurrent board',position=0,kind='main'",
        &[&workspace],
    )
    .unwrap();
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "concurrent-reader", "password").unwrap();
    let origin = format!("http://127.0.0.1:{}", host.port);
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        r#"{"identifier":"concurrent-reader","password":"password"}"#,
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let query = |board| {
        json!({"query": format!(
            "query {{ mainTableWindow(boardId: \"{board}\", offset:0, limit:48) {{ offset items {{ id }} }} }}"
        )})
    };
    let mut blocker = f.connect();
    let pid: i32 = blocker
        .query_one("SELECT pg_backend_pid()", &[])
        .unwrap()
        .get(0);
    let mut lock = blocker.transaction().unwrap();
    lock.query_one(
        "SELECT board_id FROM board_policies WHERE board_id=$1 FOR UPDATE",
        &[&f.board],
    )
    .unwrap();
    std::thread::scope(|scope| {
        let delayed = scope.spawn(|| gql(host.port, Some(token.encoded()), query(f.board)));
        // Wait for the actual page authorization to block, rather than assuming
        // the request has reached a worker after a fixed delay.
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let waiting: i64 = db.query_one(
                "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type='Lock' AND pid<>$1 AND query LIKE '%SELECT 1 FROM board_policies%'",
                &[&pid],
            ).unwrap().get(0);
            if waiting > 0 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "page did not reach its database lock"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        for browser in [false, true, false, true] {
            let reply = if browser {
                send(
                    host.port,
                    "POST",
                    "/web/api/graphql",
                    &[
                        ("Origin", &origin),
                        ("Boardcraft-Web", &binding),
                        ("Cookie", cookie),
                    ],
                    &query(second.id().as_uuid()).to_string(),
                )
            } else {
                gql(
                    host.port,
                    Some(token.encoded()),
                    query(second.id().as_uuid()),
                )
            };
            assert_eq!(reply.status, 200);
            let body = json_body(&reply);
            assert!(body.get("errors").is_none(), "{body}");
            assert_eq!(body["data"]["mainTableWindow"]["offset"], 0);
        }
        lock.rollback().unwrap();
        let reply = delayed.join().unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(
            json_body(&reply)["data"]["mainTableWindow"]["items"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    });
}

#[test]
fn table_pages_only_hydrate_visible_cells_and_keep_hidden_formula_dependencies() {
    use boardcraft_client::{
        CellValue, EditClient, SaveBoardView, TableViewQuery, TableWindow, ViewKind, ViewSettings,
        gql,
    };
    let f = Fixture::with_titles(["Visible calculation", "Empty inputs"]);
    let owner = f.seed_account("visible-cells-owner", "password", Role::Owner);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible cells',0,true,true)", &[&workspace, &owner]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='Visible cells',position=0,kind='main' WHERE board_id=$1", &[&f.board, &workspace]).unwrap();
    let number = Uuid::new_v4();
    let retained_number = Uuid::new_v4();
    let end = Uuid::new_v4();
    let retained_start = Uuid::new_v4();
    let intermediate = Uuid::new_v4();
    let result = Uuid::new_v4();
    let progress = Uuid::new_v4();
    let status: Uuid = db.query_one("SELECT id FROM board_columns WHERE board_id=$1 AND kind='status' ORDER BY position,id LIMIT 1", &[&f.board]).unwrap().get(0);
    for (position, (id, kind, state)) in [
        (number, "number", 0_i16),
        (retained_number, "number", 1),
        (end, "date", 0),
        (retained_start, "date", 1),
        (intermediate, "formula", 0),
        (result, "formula", 0),
        (progress, "progress_tracking", 0),
    ]
    .into_iter()
    .enumerate()
    {
        db.execute("INSERT INTO board_columns(id,board_id,title,kind,position,state,formula_expression) VALUES($1,$2,$3,$4,$5,$6,CASE WHEN $4='formula' THEN '0' ELSE NULL END)", &[&id, &f.board, &format!("Input {position}"), &kind, &((position + 10) as i64), &state]).unwrap();
    }
    // Keep hidden specialist columns in the definition while omitting their
    // counts, relationships, timers and other derived values from each page.
    for (position, kind) in [
        "files",
        "connect_boards",
        "time_tracking",
        "auto_number",
        "button",
    ]
    .into_iter()
    .enumerate()
    {
        db.execute(
            "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,$3,$3,$4)",
            &[&Uuid::new_v4(), &f.board, &kind, &((position + 20) as i64)],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE board_columns SET formula_expression=$2 WHERE id=$1",
        &[
            &intermediate,
            &format!("{{{number}}} + {{{retained_number}}}"),
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE board_columns SET formula_expression=$2 WHERE id=$1",
        &[
            &result,
            &format!("{{{intermediate}}} * 2 + DAYS({{{end}}}, {{{retained_start}}})"),
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE board_columns SET progress_sources=$2,progress_weights=ARRAY[10000] WHERE id=$1",
        &[&progress, &vec![status]],
    )
    .unwrap();
    for (id, value) in [(number, "7"), (retained_number, "5")] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,number_value) VALUES($1,$2,$3,'number',1,$4::text::numeric)", &[&f.board, &id, &FIRST, &value]).unwrap();
    }
    for (id, value) in [(end, "2026-12-14"), (retained_start, "2026-12-10")] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value) VALUES($1,$2,$3,'date',1,$4::text::date)", &[&f.board, &id, &FIRST, &value]).unwrap();
    }
    db.execute(
        "UPDATE status_labels SET is_done=true WHERE column_id=$1 AND key='done'",
        &[&status],
    )
    .unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,'done') ON CONFLICT(column_id,item_id) DO UPDATE SET value='done'", &[&f.board, &status, &FIRST]).unwrap();
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "visible-cells-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let definitions = client.read_column_structure(f.board).unwrap();
    let hidden: Vec<_> = definitions
        .columns
        .iter()
        .filter(|column| column.id != result && column.id != progress)
        .map(|column| column.id.to_string())
        .collect();
    let mut settings = ViewSettings::default();
    settings.hidden_column_ids = hidden.clone();
    let saved = client
        .save_board_view(
            f.board,
            &SaveBoardView::new(
                Uuid::new_v4(),
                "Calculations only".into(),
                0,
                ViewKind::Table,
                settings.clone(),
            ),
        )
        .unwrap();
    let saved_query = TableViewQuery::saved(Some(saved.id));
    let stored = store::read_visible_column_window(
        &mut db,
        BoardId::new(f.board).unwrap(),
        &[FIRST, SECOND],
        &hidden,
    )
    .unwrap();
    assert_eq!(stored.cells.len(), 4);
    // A reveal preview must use its own effective settings even though its
    // saved-view snapshot still contains the accepted hidden column list.
    let revealed_query = TableViewQuery::preview(Some(saved.id), ViewSettings::default());
    let full = client
        .read_table_window(f.board, &revealed_query, 0, 48)
        .unwrap();
    let sparse = client
        .read_table_window(f.board, &saved_query, 0, 48)
        .unwrap();
    assert_eq!(sparse.items, full.items);
    assert_eq!(sparse.columns.columns, full.columns.columns);
    assert_eq!(sparse.columns.hidden_columns, full.columns.hidden_columns);
    assert_eq!(sparse.columns.cells.len(), 4);
    assert!(sparse.status.is_none());
    assert!(full.status.is_some());
    assert!(
        full.columns
            .cells
            .iter()
            .any(|cell| cell.column_id == number)
    );
    assert!(
        full.columns
            .cells
            .iter()
            .any(|cell| cell.column_id == intermediate)
    );
    for cell in &sparse.columns.cells {
        assert!(cell.column_id == result || cell.column_id == progress);
        assert!(full.columns.cells.iter().any(|full| full == cell));
    }
    assert!(
        matches!(&sparse.columns.cells.iter().find(|cell| cell.column_id == result && cell.item_id == FIRST).unwrap().value,
        CellValue::Formula(value) if value.number_text.as_deref() == Some("28") && value.error.is_none())
    );
    assert!(matches!(
        &sparse
            .columns
            .cells
            .iter()
            .find(|cell| cell.column_id == progress && cell.item_id == FIRST)
            .unwrap()
            .value,
        CellValue::ProgressTracking(10000)
    ));
    assert!(
        matches!(&sparse.columns.cells.iter().find(|cell| cell.column_id == result && cell.item_id == SECOND).unwrap().value,
        CellValue::Formula(value) if value.number_text.is_none() && value.error.is_some())
    );
    let origin = format!("http://127.0.0.1:{}", host.port);
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        r#"{"identifier":"visible-cells-owner","password":"password"}"#,
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let browser = |query: &TableViewQuery| {
        let call = gql::translate(
            "POST",
            &format!("/navigation/boards/{}/main-table/window/0/48", f.board),
            Some(&serde_json::to_value(query).unwrap()),
        )
        .unwrap();
        let reply = send(
            host.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", &origin),
                ("Boardcraft-Web", &binding),
                ("Cookie", cookie),
            ],
            &json!({"query":call.document,"variables":call.variables}).to_string(),
        );
        assert_eq!(reply.status, 200);
        gql::decode::<TableWindow>(&call, &json_body(&reply))
            .unwrap()
            .0
    };
    let browser_sparse = browser(&saved_query);
    assert_eq!(browser_sparse.columns, sparse.columns);
    assert!(browser_sparse.status.is_none());
    let browser_full = browser(&revealed_query);
    assert_eq!(browser_full.columns, full.columns);
    assert!(browser_full.status.is_some());
    // A fully hidden page has identities and definitions, without cell values.
    let mut none = settings;
    none.hidden_column_ids
        .extend([result.to_string(), progress.to_string()]);
    let none = TableViewQuery::preview(Some(saved.id), none);
    for page in [
        client.read_table_window(f.board, &none, 0, 48).unwrap(),
        browser(&none),
    ] {
        assert_eq!(page.items, full.items);
        assert_eq!(page.columns.columns, full.columns.columns);
        assert!(page.columns.cells.is_empty());
        assert!(page.status.is_none());
    }
    assert_eq!(
        client
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .iter()
            .find(|view| view.id == saved.id)
            .unwrap()
            .settings
            .as_ref()
            .unwrap()
            .hidden_column_ids,
        hidden
    );
}

#[test]
fn item_gallery_upload_without_files_column_replays_and_checks_browser_access() {
    use boardcraft_client::{EditClient, EditError, UploadItemFile};
    let f = Fixture::start();
    let owner = f.seed_account("gallery-owner", "password", Role::Owner);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Gallery',0,true,true)", &[&workspace,&owner]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='Gallery',position=0,kind='main' WHERE board_id=$1", &[&f.board,&workspace]).unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "gallery-owner", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let upload = UploadItemFile::new(
        Uuid::new_v4(),
        "a+b &😀.txt".into(),
        b"gallery bytes".to_vec(),
        1,
    );
    let accepted = client.upload_item_file(f.board, FIRST, &upload).unwrap();
    assert_eq!(accepted.name, upload.name);
    assert_eq!(accepted.post_id, None);
    assert_eq!(
        client.upload_item_file(f.board, FIRST, &upload).unwrap(),
        accepted
    );
    assert_eq!(
        client.read_item_file(f.board, FIRST, upload.id).unwrap(),
        upload.content
    );
    let page = client.read_item_files(f.board, FIRST, 0).unwrap();
    assert_eq!((page.total_count, page.item_revision), (1, 2));
    let mut changed = upload.clone();
    changed.content.push(1);
    assert_eq!(
        client.upload_item_file(f.board, FIRST, &changed),
        Err(EditError::Conflict)
    );
    let stale = UploadItemFile::new(Uuid::new_v4(), "stale.txt".into(), vec![1], 1);
    assert_eq!(
        client.upload_item_file(f.board, FIRST, &stale),
        Err(EditError::Conflict)
    );
    assert!(client.read_item_file(f.board, SECOND, upload.id).is_err());
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"gallery-owner","password":"password"}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let browser_upload = UploadItemFile::new(
        Uuid::new_v4(),
        "browser.txt".into(),
        b"browser bytes".to_vec(),
        2,
    );
    let path = format!("/web/api{}", browser_upload.path(f.board, FIRST));
    assert_eq!(
        send(
            web.port,
            "POST",
            &path,
            &[("Content-Type", "application/octet-stream")],
            "browser bytes"
        )
        .status,
        403
    );
    let fields = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie),
        ("Boardcraft-Web", binding.as_str()),
        ("Content-Type", "application/octet-stream"),
    ];
    let reply = send(web.port, "POST", &path, &fields, "browser bytes");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        send(web.port, "POST", &path, &fields, "browser bytes").status,
        200
    );
    // Item-gallery Previous/Next follows oldest-first source order. Files
    // columns retain their separate newest-first rule.
    assert_eq!(
        client
            .read_item_files(f.board, FIRST, 0)
            .unwrap()
            .files
            .iter()
            .map(|file| file.id)
            .collect::<Vec<_>>(),
        vec![upload.id, browser_upload.id]
    );
    db.execute(
        "UPDATE column_files SET created_at='2026-12-13T00:00:00Z' WHERE id=ANY($1)",
        &[&vec![upload.id, browser_upload.id]],
    )
    .unwrap();
    let mut same_time = vec![upload.id, browser_upload.id];
    same_time.sort_unstable();
    assert_eq!(
        client
            .read_item_files(f.board, FIRST, 0)
            .unwrap()
            .files
            .iter()
            .map(|file| file.id)
            .collect::<Vec<_>>(),
        same_time
    );
    let no_columns: i64 = db
        .query_one(
            "SELECT count(*) FROM board_columns WHERE board_id=$1 AND kind='files'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    assert_eq!(no_columns, 0);
    db.execute("UPDATE accounts SET role='viewer' WHERE id=$1", &[&owner])
        .unwrap();
    assert_eq!(
        client.upload_item_file(f.board, FIRST, &upload),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        send(web.port, "POST", &path, &fields, "browser bytes").status,
        403
    );
    assert_eq!(
        client
            .read_item_files(f.board, FIRST, 0)
            .unwrap()
            .total_count,
        2
    );
}

#[test]
fn linked_update_opens_off_page_roots_and_only_the_requested_reply_in_each_transport() {
    use boardcraft_client::{EditClient, EditError, LinkedUpdate, gql};
    let f = Fixture::with_titles(["Linked item", "Other item"]);
    let owner = f.seed_account("linked-owner", "password", Role::Owner);
    let viewer = f.seed_account("linked-viewer", "password", Role::Viewer);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Linked updates',0,true,true)", &[&workspace,&owner]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='Linked updates',position=0,kind='main' WHERE board_id=$1", &[&f.board,&workspace]).unwrap();
    let root = Uuid::new_v4();
    let reply = Uuid::new_v4();
    let sibling = Uuid::new_v4();
    db.execute("INSERT INTO item_updates(id,board_id,item_id,author_id,body,created_at) VALUES($1,$2,$3,$4,'Off-page root','2000-01-01T00:00:00Z')", &[&root,&f.board,&FIRST,&owner]).unwrap();
    for id in [reply, sibling] {
        db.execute("INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body) VALUES($1,$2,$3,$4,$5,'Reply')", &[&id,&f.board,&FIRST,&root,&owner]).unwrap();
    }
    for _ in 0..100 {
        db.execute("INSERT INTO item_updates(id,board_id,item_id,author_id,body) VALUES($1,$2,$3,$4,'Newer root')", &[&Uuid::new_v4(),&f.board,&FIRST,&owner]).unwrap();
    }
    // Metadata is bounded independently of content and of the ordinary feed's page.
    for _ in 0..201 {
        db.execute("INSERT INTO column_files(id,board_id,item_id,owner_id,name,size,content_type,content,post_id) VALUES($1,$2,$3,$4,'linked.txt',1,'application/octet-stream',$5,$6)", &[&Uuid::new_v4(),&f.board,&FIRST,&owner,&vec![42u8],&reply]).unwrap();
    }
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "linked-owner", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let first_page = client.read_conversation(f.board, FIRST, 0).unwrap();
    assert!(first_page.has_more && !first_page.posts.iter().any(|post| post.id == root));
    let linked_root = client.read_linked_update(f.board, FIRST, root).unwrap();
    assert_eq!(
        linked_root
            .posts
            .iter()
            .map(|post| post.id)
            .collect::<Vec<_>>(),
        vec![root]
    );
    let linked = client.read_linked_update(f.board, FIRST, reply).unwrap();
    assert_eq!(
        linked.posts.iter().map(|post| post.id).collect::<Vec<_>>(),
        vec![root, reply]
    );
    assert_eq!(
        linked
            .posts
            .iter()
            .map(|post| post.files.len())
            .sum::<usize>(),
        200
    );
    assert!(linked.posts[1].files.iter().all(|file| !file.can_remove));
    assert_eq!(
        client.read_linked_update(f.board, SECOND, reply),
        Err(EditError::Missing)
    );
    let viewer_token = sign_in(&f.schema.config, "linked-viewer", "password").unwrap();
    let reader = EditClient::with_bearer(native.port, viewer_token.encoded()).unwrap();
    assert!(
        reader
            .read_linked_update(f.board, FIRST, reply)
            .unwrap()
            .posts
            .iter()
            .all(|post| !post.can_edit)
    );
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"linked-owner","password":"password"}).to_string(),
    );
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let call = gql::translate(
        "GET",
        &format!(
            "/navigation/conversations/{}/{FIRST}/linked?post_id={reply}",
            f.board
        ),
        None,
    )
    .unwrap();
    let body = json!({"query":call.document,"variables":call.variables}).to_string();
    let accepted = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &[
            ("Origin", &origin),
            ("Cookie", cookie),
            ("Boardcraft-Web", &binding),
        ],
        &body,
    );
    let (browser, _) = gql::decode::<LinkedUpdate>(&call, &json_body(&accepted)).unwrap();
    assert_eq!(browser.checked(f.board, FIRST, reply).unwrap(), linked);
    assert_ne!(
        send(
            web.port,
            "POST",
            "/web/api/graphql",
            &[("Origin", &origin)],
            &body
        )
        .status,
        200
    );
    db.execute(
        "UPDATE item_updates SET source_id='monday:historical' WHERE id=$1",
        &[&reply],
    )
    .unwrap();
    assert!(
        !client
            .read_linked_update(f.board, FIRST, reply)
            .unwrap()
            .posts[1]
            .can_edit
    );
    db.execute("UPDATE item_updates SET deleted=true WHERE id=$1", &[&root])
        .unwrap();
    assert_eq!(
        client.read_linked_update(f.board, FIRST, reply),
        Err(EditError::Missing)
    );
    db.execute(
        "UPDATE item_updates SET deleted=false WHERE id=$1",
        &[&root],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$2 WHERE id=$1",
        &[&FIRST, &SECOND],
    )
    .unwrap();
    db.execute("UPDATE board_items SET state=1 WHERE id=$1", &[&SECOND])
        .unwrap();
    assert_eq!(
        client.read_linked_update(f.board, FIRST, reply),
        Err(EditError::Missing)
    );
    assert_ne!(viewer, owner);
}

#[test]
fn item_conversations_native_browser_replay_permissions_and_revision_recovery() {
    use boardcraft_client::{
        ChangePost, ConversationPage, EditClient, EditError, PostAction, PostAttachment, SavePost,
        gql,
    };
    let f = Fixture::with_titles(["Conversation", "Other"]);
    let owner = f.seed_account("post-owner", "password", Role::Owner);
    let mentioned = f.seed_account("post-viewer", "password", Role::Viewer);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Conversations',0,true,true)", &[&workspace,&owner]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Conversations',position=0,kind='main' WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "post-owner", "password").unwrap();
    let viewer_token = sign_in(&f.schema.config, "post-viewer", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let viewer = EditClient::with_bearer(native.port, viewer_token.encoded()).unwrap();
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"post-owner","password":"password"}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let captured = client
        .captured_item_activity(f.board, FIRST, 0, "")
        .unwrap();
    assert_eq!(captured.total_count, 0);
    assert_eq!(
        captured.notice,
        "No imported activity history is available for this item."
    );
    assert_eq!(
        viewer
            .captured_item_activity(f.board, FIRST, 0, "")
            .unwrap(),
        captured
    );
    let captured_call = gql::translate(
        "GET",
        &boardcraft_client::captured_activity_path(f.board, FIRST, 0, ""),
        None,
    )
    .unwrap();
    let captured_reply = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &[
            ("Origin", origin.as_str()),
            ("Cookie", cookie),
            ("Boardcraft-Web", binding.as_str()),
        ],
        &json!({"query":captured_call.document,"variables":captured_call.variables}).to_string(),
    );
    let (browser_captured, _) = gql::decode::<boardcraft_client::CapturedActivityPage>(
        &captured_call,
        &json_body(&captured_reply),
    )
    .unwrap();
    assert_eq!(browser_captured, captured);
    let special = client
        .captured_item_activity(f.board, FIRST, 0, "  Alex + % & 🙂  ")
        .unwrap();
    assert_eq!(special.search, "Alex + % & 🙂");
    assert_eq!(special.total_count, 0);
    assert!(
        client
            .captured_item_activity(f.board, FIRST, 0, &"a".repeat(201))
            .is_err()
    );
    assert!(
        client
            .captured_item_activity(Uuid::new_v4(), FIRST, 0, "")
            .is_err()
    );
    let browser = |method: &str, path: &str, input: Option<Value>| {
        let call = gql::translate(method, path, input.as_ref()).unwrap();
        let reply = send(
            web.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", origin.as_str()),
                ("Cookie", cookie),
                ("Boardcraft-Web", binding.as_str()),
            ],
            &json!({"query":call.document,"variables":call.variables}).to_string(),
        );
        gql::decode::<ConversationPage>(&call, &json_body(&reply)).map(|(page, _)| page)
    };
    let path = format!("/navigation/conversations/{}/{}", f.board, FIRST);
    assert_eq!(
        client.item_update_email(f.board, FIRST),
        Err(EditError::IncomingItemEmailNotConfigured)
    );
    assert_eq!(
        viewer.item_update_email(f.board, FIRST),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        browser("POST", &format!("{path}/email"), None),
        Err(EditError::IncomingItemEmailNotConfigured)
    );
    assert_eq!(
        browser("GET", &format!("{path}?offset=0"), None)
            .unwrap()
            .total_count,
        0
    );
    let input = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: format!(
            "<p>First <b>update</b> <span data-type=\"mention\" data-id=\"{mentioned}\">@mention</span></p>"
        ),
        body_format: "html".into(),
        attachments: vec![PostAttachment {
            id: Uuid::new_v4(),
            name: "review.bin".into(),
            content: vec![255; 300_000],
        }],
    };
    let accepted = client.save_post(f.board, FIRST, &input).unwrap();
    let gallery = client.read_item_files(f.board, FIRST, 0).unwrap();
    assert!(gallery.files.iter().all(|file| !file.can_remove));
    assert_eq!(
        client.remove_item_file(
            f.board,
            FIRST,
            input.attachments[0].id,
            gallery.item_revision
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!((accepted.total_count, accepted.item_revision), (1, 2));
    assert_eq!(accepted.posts[0].author_name, "post-owner");
    assert_eq!(accepted.posts[0].mention_ids, [mentioned.to_string()]);
    assert_eq!(accepted.posts[0].files.len(), 1);
    assert_eq!(accepted.posts[0].files[0].post_id, Some(input.id));
    assert_eq!(
        client
            .read_item_file(f.board, FIRST, input.attachments[0].id)
            .unwrap(),
        input.attachments[0].content
    );
    assert_eq!(client.save_post(f.board, FIRST, &input).unwrap(), accepted);
    let notices: i64 = db
        .query_one(
            "SELECT count(*) FROM notification_deliveries WHERE recipient_id=$1 AND kind='mention'",
            &[&mentioned],
        )
        .unwrap()
        .get(0);
    assert_eq!(notices, 1, "accepted upload replay must not notify twice");
    let mut lost_file = input.clone();
    lost_file.attachments.clear();
    lost_file.body = accepted.posts[0].body.clone();
    assert_eq!(
        client.save_post(f.board, FIRST, &lost_file).unwrap(),
        accepted
    );
    let mut changed_file = input.clone();
    changed_file.attachments[0].content.push(b'!');
    assert_eq!(
        client.save_post(f.board, FIRST, &changed_file),
        Err(EditError::Conflict)
    );
    let mut invalid = input.clone();
    invalid.id = Uuid::new_v4();
    invalid.body = format!(
        "<span data-type=\"mention\" data-id=\"{}\">@unknown</span>",
        Uuid::new_v4()
    );
    invalid.attachments[0].id = Uuid::new_v4();
    assert_eq!(
        client.save_post(f.board, FIRST, &invalid),
        Err(EditError::PostContent(
            boardcraft_client::PostContentError::MentionUnavailable
        ))
    );
    let absent: bool = db.query_one("SELECT NOT EXISTS(SELECT 1 FROM item_updates WHERE id=$1) AND NOT EXISTS(SELECT 1 FROM column_files WHERE id=$2)", &[&invalid.id,&invalid.attachments[0].id]).unwrap().get(0);
    assert!(
        absent,
        "rejected mention and its binary attachment commit together"
    );
    let mut collision = input.clone();
    collision.id = Uuid::new_v4();
    collision.attachments.push(PostAttachment {
        id: Uuid::new_v4(),
        name: "must-not-commit.txt".into(),
        content: b"Atomic".to_vec(),
    });
    assert_eq!(
        client.save_post(f.board, FIRST, &collision),
        Err(EditError::Conflict)
    );
    let absent: bool = db.query_one("SELECT NOT EXISTS(SELECT 1 FROM item_updates WHERE id=$1) AND NOT EXISTS(SELECT 1 FROM column_files WHERE id=$2)", &[&collision.id,&collision.attachments[1].id]).unwrap().get(0);
    assert!(
        absent,
        "one conflicting asset rejects the whole update and remaining files"
    );
    assert_eq!(
        browser("GET", &format!("{path}?offset=0"), None).unwrap(),
        accepted
    );
    let readonly = viewer.read_conversation(f.board, FIRST, 0).unwrap();
    assert!(!readonly.can_write && !readonly.posts[0].can_edit);
    assert_eq!(
        viewer.save_post(f.board, FIRST, &input),
        Err(EditError::PermissionDenied)
    );
    let reply = SavePost {
        id: Uuid::new_v4(),
        parent_id: Some(input.id),
        item_revision: 1,
        body: "Browser reply".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    let after_reply = browser("POST", &path, Some(serde_json::to_value(&reply).unwrap())).unwrap();
    assert_eq!(
        (
            after_reply.total_count,
            after_reply.posts.len(),
            after_reply.item_revision
        ),
        (1, 2, 3)
    );
    assert_eq!(
        client.read_conversation(f.board, FIRST, 0).unwrap(),
        after_reply
    );
    let mut edit = input.clone();
    edit.item_revision = 2;
    edit.body = "Stale draft".into();
    assert_eq!(
        client.save_post(f.board, FIRST, &edit),
        Err(EditError::Conflict)
    );
    edit.item_revision = 3;
    edit.attachments.clear();
    let saved = client.save_post(f.board, FIRST, &edit).unwrap();
    assert!(saved.posts[0].edited);
    assert_eq!(saved.posts[0].files, accepted.posts[0].files);
    assert_eq!(
        client.save_post(f.board, FIRST, &edit).unwrap(),
        saved,
        "replay an edit which preserves existing attachments"
    );
    let notices: i64 = db
        .query_one(
            "SELECT count(*) FROM notification_deliveries WHERE recipient_id=$1 AND kind='mention'",
            &[&mentioned],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        notices, 1,
        "editing retained mentions does not notify again"
    );
    let pin = ChangePost {
        id: input.id,
        item_revision: 4,
        action: PostAction::Pin,
        value: true,
        reaction: None,
    };
    assert!(
        browser(
            "POST",
            &format!("{path}/change"),
            Some(serde_json::to_value(&pin).unwrap())
        )
        .unwrap()
        .posts[0]
            .pinned
    );
    let react = ChangePost {
        id: input.id,
        item_revision: 5,
        action: PostAction::React,
        value: true,
        reaction: Some("like".into()),
    };
    let reacted = client.change_post(f.board, FIRST, &react).unwrap();
    assert!(reacted.posts[0].reactions[0].selected);
    assert_eq!(reacted.posts[0].reactions[0].count, 1);
    let delete = ChangePost {
        id: input.id,
        item_revision: 6,
        action: PostAction::Delete,
        value: true,
        reaction: None,
    };
    assert!(
        client
            .change_post(f.board, FIRST, &delete)
            .unwrap()
            .posts
            .is_empty()
    );
    assert!(
        browser("GET", &format!("{path}?offset=0"), None)
            .unwrap()
            .posts
            .is_empty()
    );
    assert!(client.save_post(f.board, FIRST, &input).is_err());
    assert!(
        client
            .read_conversation(f.board, SECOND, 0)
            .unwrap()
            .posts
            .is_empty()
    );
    assert_eq!(
        client.read_conversation(f.board, FIRST, 1),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        client.read_conversation(Uuid::new_v4(), FIRST, 0),
        Err(EditError::PermissionDenied)
    );
    // The product's policy uses 100 roots per page, independent of replies.
    let mut tx = db.transaction().unwrap();
    for n in 0..101 {
        store::conversations::save(
            &mut tx,
            BoardId::new(f.board).unwrap(),
            ItemId::new(FIRST).unwrap(),
            owner,
            true,
            &store::conversations::SavePost {
                id: Uuid::new_v4(),
                parent_id: None,
                item_revision: 1,
                body: format!("Paged update {n}"),
                body_format: "markdown".into(),
                attachments: Vec::new(),
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let first = browser("GET", &format!("{path}?offset=0"), None).unwrap();
    assert_eq!(
        (first.total_count, first.posts.len(), first.has_more),
        (101, 100, true)
    );
    assert_eq!(client.read_conversation(f.board, FIRST, 0).unwrap(), first);
    let last = browser("GET", &format!("{path}?offset=100"), None).unwrap();
    assert_eq!(
        (last.total_count, last.posts.len(), last.has_more),
        (101, 1, false)
    );
    assert_eq!(client.read_conversation(f.board, FIRST, 100).unwrap(), last);
    let media = Uuid::new_v4();
    let mut rich = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: format!("<p>Keep this text</p><a data-reference-attachment=\"{media}\">file</a>"),
        body_format: "editor".into(),
        attachments: vec![PostAttachment {
            id: media,
            name: "inline.txt".into(),
            content: b"Embedded media".to_vec(),
        }],
    };
    let accepted = client.save_post(f.board, SECOND, &rich).unwrap();
    rich.attachments.clear();
    rich.item_revision = accepted.item_revision;
    rich.body = "<p>Keep this text</p>".into();
    let second_path = format!("/navigation/conversations/{}/{}", f.board, SECOND);
    let removed = browser(
        "POST",
        &second_path,
        Some(serde_json::to_value(&rich).unwrap()),
    )
    .unwrap();
    assert_eq!(removed.posts[0].files.len(), 1);
    assert_eq!(
        client.read_item_file(f.board, SECOND, media),
        Ok(b"Embedded media".to_vec())
    );
    assert_eq!(client.save_post(f.board, SECOND, &rich).unwrap(), removed);
    let purge_count: i64 = db
        .query_one(
            "SELECT count(*) FROM job_queue WHERE idempotency_key=$1",
            &[&format!("purge-file:{media}")],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        purge_count, 0,
        "editing content keeps the associated attachment"
    );
}

#[test]
fn view_catalogue_presets_drive_atomic_table_queries_and_personal_order() {
    use boardcraft_client::{
        DeleteView, DuplicateView, EditClient, EditError, ReorderViews, SaveBoardView,
        TableViewQuery, ViewKind, ViewSettings, gql,
    };
    let f = Fixture::with_titles(["Alpha", "Beta"]);
    let owner = f.seed_account("catalogue-owner", "password", Role::Owner);
    let peer = f.seed_account("catalogue-peer", "password", Role::Member);
    let viewer = f.seed_account("catalogue-viewer", "password", Role::Viewer);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Views',0,true,false)",&[&workspace,&owner]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Views',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    db.execute("UPDATE board_groups SET name='Approved Bug Fix Development' WHERE board_id=$1 AND id='main'",&[&f.board]).unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,colour,position,active) VALUES($1,'feature','Approved New Feature Development','#579bfc',1,true)",&[&f.board]).unwrap();
    for account in [peer, viewer] {
        db.execute(
            "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2)",
            &[&workspace, &account],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&f.board, &account],
        )
        .unwrap();
    }
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    db.execute(
        "UPDATE board_columns SET title='Status' WHERE id=$1",
        &[&status],
    )
    .unwrap();
    for (key, name, position) in [
        ("backlog", "In Backlog", 10_i16),
        ("please", "Done - Please Update", 11),
        ("notdoing", "Not Doing", 12),
    ] {
        db.execute("INSERT INTO status_labels(column_id,key,label,color,position) VALUES($1,$2,$3,'#579bfc',$4)",&[&status,&key,&name,&position]).unwrap();
    }
    let mut ids = std::collections::HashMap::new();
    for (index, (name, kind)) in [
        ("Assigned", "people"),
        ("Entered", "people"),
        ("Notify", "people"),
        ("Due", "date"),
        ("Priority", "status"),
        ("Complexity", "status"),
        ("Category", "status"),
        ("Completed", "date"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = Uuid::new_v4();
        ids.insert(name, id);
        db.execute(
            "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,$3,$4,$5)",
            &[&id, &f.board, &name, &kind, &((index + 1) as i64)],
        )
        .unwrap();
        if kind == "status" {
            db.execute("DELETE FROM status_labels WHERE column_id=$1", &[&id])
                .unwrap();
            db.execute("INSERT INTO status_labels(column_id,key,label,color,position) VALUES($1,'low','Low','#579bfc',0),($1,'high','High','#fdab3d',1),($1,'empty','','#c4c4c4',2)",&[&id]).unwrap();
        }
    }
    for (item, person) in [(FIRST, owner), (SECOND, peer)] {
        for role in ["Assigned", "Entered", "Notify"] {
            db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,people) VALUES($1,$2,$3,'people',1,$4)",&[&f.board,&ids[role],&item,&vec![person.to_string()]]).unwrap();
        }
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,$4)",&[&f.board,&ids["Priority"],&item,&if item==FIRST{"low"}else{"high"}]).unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value) VALUES($1,$2,$3,'date',1,(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date+$4::int)",&[&f.board,&ids["Due"],&item,&if item==FIRST{-1_i32}else{1}]).unwrap();
    }
    db.execute(
        "UPDATE board_items SET position=CASE WHEN id=$2 THEN 10 ELSE 0 END WHERE board_id=$1",
        &[&f.board, &FIRST],
    )
    .unwrap();
    let child = Uuid::new_v4();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id) VALUES($1,$2,'main','Child never filters itself',0,$3)",&[&child,&f.board,&FIRST]).unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "catalogue-owner", "password").unwrap();
    let peer_token = sign_in(&f.schema.config, "catalogue-peer", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let other = EditClient::with_bearer(host.port, peer_token.encoded()).unwrap();
    let viewer_token = sign_in(&f.schema.config, "catalogue-viewer", "password").unwrap();
    let reader = EditClient::with_bearer(host.port, viewer_token.encoded()).unwrap();
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let browser = |identity: &str, method: &str, path: &str, input: Option<Value>| {
        let login = send(
            web.port,
            "POST",
            "/web/api/session",
            &[("Origin", &origin), ("Boardcraft-Web", "login")],
            &json!({"identifier":identity,"password":"password"}).to_string(),
        );
        assert_eq!(login.status, 200);
        let binding: String = serde_json::from_str(&login.body).unwrap();
        let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
        let call = gql::translate(method, path, input.as_ref()).unwrap();
        let reply = send(
            web.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", &origin),
                ("Cookie", cookie),
                ("Boardcraft-Web", &binding),
            ],
            &json!({"query":call.document,"variables":call.variables}).to_string(),
        );
        gql::decode::<Value>(&call, &json_body(&reply)).map(|(value, _)| value)
    };
    let catalog = client.read_view_catalog(f.board).unwrap();
    assert_eq!(
        catalog
            .views
            .iter()
            .map(|view| view.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Main table",
            "TODO for me",
            "Charts",
            "Entered by me",
            "Notify for me",
            "Due Tasks",
            "Priority View",
            "Next in line"
        ]
    );
    assert_eq!(catalog.selection_revision, 0);
    let main = catalog.views[0].id;
    let todo = catalog.views[1].id;
    let due = catalog.views[5].id;
    let priority = catalog.views[6].id;
    assert!(catalog.views[0].is_main);
    let query = TableViewQuery::saved(Some(todo));
    let read = client.read_table_structure(f.board, &query).unwrap();
    assert_eq!(read.saved_view().unwrap().id, todo);
    assert_eq!(
        read.groups()
            .iter()
            .map(|group| group.item_count())
            .sum::<usize>(),
        2
    );
    assert!(read.search_revision().is_some());
    let page = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(
        page.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        [FIRST, child]
    );
    assert!(
        page.items
            .iter()
            .all(|item| item.group_id.as_deref() == Some("main"))
    );
    assert_eq!(page.search_revision, read.search_revision());
    let peer_page = other.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(
        peer_page
            .items
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [SECOND]
    );
    // Any writer may maintain a preset; an ordinary shared definition retains ownership.
    let preset = catalog.views.iter().find(|view| view.id == todo).unwrap();
    assert_eq!(
        other
            .save_board_view(
                f.board,
                &SaveBoardView::new(
                    todo,
                    preset.name.clone(),
                    preset.revision,
                    ViewKind::Table,
                    preset.settings.clone().unwrap()
                )
            )
            .unwrap()
            .revision,
        2
    );
    let due_page = client
        .read_table_window(f.board, &TableViewQuery::saved(Some(due)), 0, 48)
        .unwrap();
    assert_eq!(due_page.items[0].id, FIRST);
    let selected = client.select_board_view(f.board, todo).unwrap();
    assert_eq!(selected.selection_revision, 2);
    assert_eq!(
        client
            .read_table_structure(f.board, &TableViewQuery::saved(None))
            .unwrap()
            .saved_view()
            .unwrap()
            .id,
        todo
    );
    assert_eq!(
        other.read_view_catalog(f.board).unwrap().selected_view_id,
        main
    );
    let mut order = selected
        .views
        .iter()
        .map(|view| view.id)
        .collect::<Vec<_>>();
    order.reverse();
    let ordered = client
        .reorder_board_views(
            f.board,
            &ReorderViews::new(
                selected.board_revision,
                Some(selected.selection_revision),
                order.clone(),
            ),
        )
        .unwrap();
    assert_eq!(
        ordered.views.iter().map(|view| view.id).collect::<Vec<_>>(),
        order
    );
    assert_eq!(ordered.board_revision, selected.board_revision);
    assert!(
        client
            .reorder_board_views(
                f.board,
                &ReorderViews::new(
                    selected.board_revision,
                    Some(selected.selection_revision),
                    order
                )
            )
            .is_err()
    );
    db.execute(
        "UPDATE item_cells SET people=$2 WHERE item_id=$1 AND column_id=$3",
        &[&SECOND, &vec![owner.to_string()], &ids["Assigned"]],
    )
    .unwrap();
    let sorted = client
        .read_table_window(f.board, &TableViewQuery::saved(Some(priority)), 0, 48)
        .unwrap();
    assert_eq!(
        sorted.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        [FIRST, child, SECOND]
    );
    let id = Uuid::new_v4();
    let mut settings = ViewSettings::default();
    settings.group_by_column_id = Some(ids["Priority"]);
    settings.show_empty_groups = true;
    let saved = client
        .save_board_view(
            f.board,
            &SaveBoardView::new(
                id,
                "By priority".into(),
                0,
                ViewKind::Table,
                settings.clone(),
            ),
        )
        .unwrap();
    assert_eq!(
        client
            .save_board_view(
                f.board,
                &SaveBoardView::new(
                    id,
                    "Lost acknowledgement".into(),
                    0,
                    ViewKind::Table,
                    ViewSettings::default()
                )
            )
            .unwrap(),
        saved
    );
    assert!(
        other
            .save_board_view(
                f.board,
                &SaveBoardView::new(id, "Not mine".into(), 1, ViewKind::Table, settings.clone())
            )
            .is_err()
    );
    // A Viewer can read the shared catalogue, but neither native nor browser mutations change it.
    let before_owner = client.read_view_catalog(f.board).unwrap();
    let before_viewer = reader.read_view_catalog(f.board).unwrap();
    assert!(before_viewer.views.iter().any(|view| view.id == id));
    let denied_save = SaveBoardView::new(
        id,
        "Viewer must not rename".into(),
        saved.revision,
        ViewKind::Table,
        settings.clone(),
    );
    assert_eq!(
        reader.save_board_view(f.board, &denied_save),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        reader.delete_board_view(f.board, id, &DeleteView::new(saved.revision)),
        Err(EditError::PermissionDenied)
    );
    for (method, path, input) in [
        (
            "PUT",
            format!("/navigation/boards/{}/views", f.board),
            serde_json::to_value(&denied_save).unwrap(),
        ),
        (
            "DELETE",
            format!("/navigation/boards/{}/views/{id}", f.board),
            serde_json::to_value(DeleteView::new(saved.revision)).unwrap(),
        ),
    ] {
        assert_eq!(
            browser("catalogue-viewer", method, &path, Some(input)),
            Err(EditError::PermissionDenied)
        );
    }
    assert_eq!(client.read_view_catalog(f.board).unwrap(), before_owner);
    assert_eq!(reader.read_view_catalog(f.board).unwrap(), before_viewer);

    // An Owner may delete another writer's ordinary view through either transport.
    for use_browser in [false, true] {
        let peer_view = other
            .save_board_view(
                f.board,
                &SaveBoardView::new(
                    Uuid::new_v4(),
                    "Peer ordinary view".into(),
                    0,
                    ViewKind::Table,
                    ViewSettings::default(),
                ),
            )
            .unwrap();
        assert_eq!(peer_view.owner, peer);
        client.select_board_view(f.board, peer_view.id).unwrap();
        other.select_board_view(f.board, peer_view.id).unwrap();
        if use_browser {
            assert_eq!(
                browser(
                    "catalogue-owner",
                    "DELETE",
                    &format!("/navigation/boards/{}/views/{}", f.board, peer_view.id),
                    Some(serde_json::to_value(DeleteView::new(peer_view.revision)).unwrap()),
                ),
                Ok(json!(true))
            );
        } else {
            assert!(
                client
                    .delete_board_view(f.board, peer_view.id, &DeleteView::new(peer_view.revision))
                    .unwrap()
            );
        }
        for account in [&client, &other] {
            let recovered = account.read_view_catalog(f.board).unwrap();
            assert_eq!(recovered.selected_view_id, main);
            assert!(!recovered.views.iter().any(|view| view.id == peer_view.id));
        }
    }

    // Presets are writer-maintained: a Member can delete one and recover every selected user.
    for (preset, use_browser) in [
        (catalog.views[3].clone(), false),
        (catalog.views[4].clone(), true),
    ] {
        client.select_board_view(f.board, preset.id).unwrap();
        other.select_board_view(f.board, preset.id).unwrap();
        if use_browser {
            assert_eq!(
                browser(
                    "catalogue-peer",
                    "DELETE",
                    &format!("/navigation/boards/{}/views/{}", f.board, preset.id),
                    Some(serde_json::to_value(DeleteView::new(preset.revision)).unwrap()),
                ),
                Ok(json!(true))
            );
        } else {
            assert!(
                other
                    .delete_board_view(f.board, preset.id, &DeleteView::new(preset.revision))
                    .unwrap()
            );
        }
        for account in [&client, &other] {
            let recovered = account.read_view_catalog(f.board).unwrap();
            assert_eq!(recovered.selected_view_id, main);
            assert!(!recovered.views.iter().any(|view| view.id == preset.id));
        }
    }
    let grouped = TableViewQuery::saved(Some(id));
    let structure = client.read_table_structure(f.board, &grouped).unwrap();
    assert_eq!(structure.view_groups().len(), 3);
    let low = structure
        .view_groups()
        .iter()
        .find(|group| group.status_label_id.as_deref() == Some("low"))
        .unwrap();
    assert!(low.source_group_id.is_none());
    assert_eq!((low.total_count, low.subitem_count), (1, 1));
    assert_eq!(
        structure
            .column_summaries()
            .iter()
            .filter(|summary| {
                summary.group_id.as_deref() == Some(low.id.as_str())
                    && summary.column_id == ids["Priority"]
            })
            .map(|summary| summary.count)
            .sum::<usize>(),
        1,
        "a projected child must not contribute to its parent's footer"
    );
    assert!(
        structure
            .column_summaries()
            .iter()
            .any(|summary| summary.group_id.as_deref() == Some(low.id.as_str()))
    );
    let selection = client
        .read_table_group_selection(f.board, &grouped, &low.id)
        .unwrap();
    assert_eq!(selection.items[0].id, FIRST);
    assert_eq!(selection.items[0].group_id.as_deref(), Some("main"));
    let all = client.read_table_window(f.board, &grouped, 0, 48).unwrap();
    assert_eq!(all.items[0].id, FIRST);
    let range = client
        .read_table_range_selection(f.board, &grouped, FIRST, SECOND)
        .unwrap();
    assert_eq!(range.items.len(), 2);
    let mut preview = settings.clone();
    preview.search = "Alpha".into();
    let preview = client
        .read_table_structure(f.board, &TableViewQuery::preview(Some(id), preview))
        .unwrap();
    assert_eq!(preview.saved_view().unwrap(), &saved);
    assert_eq!(
        preview
            .column_summaries()
            .iter()
            .filter(|summary| summary.column_id == ids["Priority"])
            .map(|summary| summary.count)
            .sum::<usize>(),
        1,
        "footer membership must follow the accepted root filter"
    );
    let mut hidden = settings.clone();
    hidden.hidden_column_ids = vec![ids["Priority"].to_string()];
    let hidden = client
        .read_table_structure(f.board, &TableViewQuery::preview(Some(id), hidden))
        .unwrap();
    assert!(
        hidden
            .column_summaries()
            .iter()
            .all(|summary| summary.column_id != ids["Priority"])
    );
    let mut flat = settings.clone();
    flat.presentation = boardcraft_client::ViewPresentation::Flat;
    let flat = TableViewQuery::preview(Some(id), flat);
    let flat_read = client.read_table_structure(f.board, &flat).unwrap();
    assert_eq!(
        flat_read
            .column_summaries()
            .iter()
            .filter(|summary| summary.column_id == ids["Priority"])
            .map(|summary| summary.count)
            .sum::<usize>(),
        2
    );
    assert!(
        flat_read
            .column_summaries()
            .iter()
            .all(|summary| summary.group_id.as_deref() == Some("$all"))
    );
    assert_eq!(
        client
            .read_table_group_selection(f.board, &flat, "$all")
            .unwrap()
            .items
            .len(),
        2
    );
    assert_eq!(
        client
            .read_table_range_selection(f.board, &flat, FIRST, SECOND)
            .unwrap()
            .groups[0]
            .group_id,
        "$all"
    );
    assert!(
        client
            .read_table_group_selection(f.board, &grouped, "$status:untrusted")
            .is_err()
    );
    let copy_id = Uuid::new_v4();
    let duplicate = client
        .duplicate_board_view(f.board, id, &DuplicateView::new(1, copy_id, "Copy".into()))
        .unwrap();
    assert_eq!(
        client
            .duplicate_board_view(
                f.board,
                id,
                &DuplicateView::new(999, copy_id, "Ignored retry".into())
            )
            .unwrap(),
        duplicate
    );
    client.select_board_view(f.board, copy_id).unwrap();
    other.select_board_view(f.board, copy_id).unwrap();
    let updated_copy = client
        .save_board_view(
            f.board,
            &SaveBoardView::new(
                copy_id,
                "Copy updated".into(),
                1,
                ViewKind::Table,
                settings.clone(),
            ),
        )
        .unwrap();
    assert_eq!(updated_copy.revision, 2);
    let before_delete = client.read_view_catalog(f.board).unwrap();
    let peer_before_delete = other.read_view_catalog(f.board).unwrap();
    assert_eq!(
        client.delete_board_view(f.board, copy_id, &DeleteView::new(1)),
        Err(EditError::Conflict)
    );
    assert_eq!(
        browser(
            "catalogue-owner",
            "DELETE",
            &format!("/navigation/boards/{}/views/{copy_id}", f.board),
            Some(serde_json::to_value(DeleteView::new(1)).unwrap()),
        ),
        Err(EditError::Conflict)
    );
    assert_eq!(client.read_view_catalog(f.board).unwrap(), before_delete);
    assert_eq!(
        other.read_view_catalog(f.board).unwrap(),
        peer_before_delete
    );
    assert_eq!(before_delete.selected_view_id, copy_id);
    assert_eq!(
        browser(
            "catalogue-owner",
            "DELETE",
            &format!("/navigation/boards/{}/views/{copy_id}", f.board),
            Some(serde_json::to_value(DeleteView::new(updated_copy.revision)).unwrap()),
        ),
        Ok(json!(true))
    );
    assert_eq!(
        client.read_view_catalog(f.board).unwrap().selected_view_id,
        main
    );
    assert_eq!(
        other.read_view_catalog(f.board).unwrap().selected_view_id,
        main
    );
    assert!(
        client
            .delete_board_view(f.board, main, &DeleteView::new(1))
            .is_err()
    );
    // Legacy rows remain private, readable with their original predicates, and explicitly read-only.
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,'empty')",&[&f.board,&status,&SECOND]).unwrap();
    let legacy = Uuid::new_v4();
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,include_empty_status) VALUES($1,$2,'Legacy','',$3,false,true)",&[&legacy,&f.board,&owner]).unwrap();
    let legacy_read = client
        .read_table_structure(f.board, &TableViewQuery::saved(Some(legacy)))
        .unwrap();
    assert!(!legacy_read.issues().is_empty());
    let legacy_page = client
        .read_table_window(f.board, &TableViewQuery::saved(Some(legacy)), 0, 48)
        .unwrap();
    assert_eq!(
        legacy_page
            .items
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [FIRST, child]
    );
    let legacy_copy = client
        .duplicate_board_view(
            f.board,
            legacy,
            &DuplicateView::new(1, Uuid::new_v4(), "Legacy copy".into()),
        )
        .unwrap();
    assert!(!legacy_copy.shared && legacy_copy.settings.is_none());

    assert!(
        !other
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .iter()
            .any(|view| view.id == legacy)
    );
    assert!(
        client
            .save_board_view(
                f.board,
                &SaveBoardView::new(
                    legacy,
                    "Legacy".into(),
                    1,
                    ViewKind::Table,
                    ViewSettings::default()
                )
            )
            .is_err()
    );
    // A legacy board may already exceed the creation cap; reads never hide accepted rows.
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared) SELECT gen_random_uuid(),$1,'Historic '||n,'',$2,false FROM generate_series(1,101) n",&[&f.board,&owner]).unwrap();
    assert!(client.read_view_catalog(f.board).unwrap().views.len() > 100);
    assert!(
        client
            .save_board_view(
                f.board,
                &SaveBoardView::new(
                    Uuid::new_v4(),
                    "Over limit".into(),
                    0,
                    ViewKind::Table,
                    ViewSettings::default()
                )
            )
            .is_err()
    );
    // A lost create acknowledgement recovers the latest definition even after a peer changes its kind.
    let before = client.read_view_catalog(f.board).unwrap();
    let same_actor_peer = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let mut dates = ViewSettings::default();
    dates.date_column_id = Some(ids["Due"]);
    let changed = same_actor_peer
        .save_board_view(
            f.board,
            &SaveBoardView::new(id, "Peer calendar".into(), 1, ViewKind::Calendar, dates),
        )
        .unwrap();
    let retried = client
        .save_board_view(
            f.board,
            &SaveBoardView::new(id, "By priority".into(), 0, ViewKind::Table, settings),
        )
        .unwrap();
    assert_eq!(retried, changed);
    assert_eq!(retried.kind, ViewKind::Calendar);
    assert_eq!(retried.revision, 2);
    let after = client.read_view_catalog(f.board).unwrap();
    assert_eq!(after.views.len(), before.views.len());
    assert_eq!(after.board_revision, before.board_revision + 1);
}

#[test]
fn forms_keep_atomic_typed_answers_files_receipts_and_revision_recovery() {
    use boardcraft_client::{
        BoardFormError, BoardFormUpload, EditClient, FormAnswerInput, SaveVisualView,
        SubmitBoardForm, ViewKind, ViewSettings,
    };
    let f = Fixture::with_titles(["Existing one", "Existing two"]);
    let owner = f.seed_account("form-owner", "password", Role::Owner);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Form workspace',0,true,false)",&[&workspace,&owner]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='Venue intake',position=0 WHERE board_id=$1",&[&f.board,&workspace]).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    let (text, people, date, number, checkbox, dropdown, timeline, files, excluded, imported) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    for (column, kind, position) in [
        (text, "text", 1_i64),
        (people, "people", 2),
        (date, "date", 3),
        (number, "number", 4),
        (checkbox, "checkbox", 5),
        (dropdown, "dropdown", 6),
        (timeline, "timeline", 7),
        (files, "files", 8),
        (excluded, "location", 9),
        (imported, "text", 10),
    ] {
        db.execute("INSERT INTO board_columns(id,board_id,title,kind,position,is_imported_connection) VALUES($1,$2,$3,$3,$4,$5)",&[&column,&f.board,&kind,&position,&(column==imported)]).unwrap();
    }
    db.execute("INSERT INTO dropdown_options(column_id,id,name,color,position,archived) VALUES($1,'first','First','#579bfc',0,false),($1,'old','Old','#579bfc',1,true)",&[&dropdown]).unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "form-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let id = Uuid::new_v4();
    let saved = client
        .save_board_form(
            f.board,
            &SaveVisualView::new(
                id,
                "Form".into(),
                0,
                ViewKind::Form,
                ViewSettings::default(),
            ),
        )
        .unwrap();
    assert!(saved.issues.is_empty());
    let mut settings = saved.settings.clone().unwrap();
    let form = settings.form.as_mut().unwrap();
    assert_eq!(form.title, "Venue intake");
    assert_eq!(form.destination_group_id, "main");
    assert_eq!(form.questions.len(), 10);
    assert_eq!(form.questions[0].column_id, "$name");
    assert!(form.questions[0].required && form.questions[0].visible);
    assert!(
        !form
            .questions
            .iter()
            .any(|q| q.column_id == excluded.to_string() || q.column_id == imported.to_string())
    );
    form.questions
        .iter_mut()
        .find(|q| q.column_id == text.to_string())
        .unwrap()
        .required = true;
    form.questions
        .iter_mut()
        .find(|q| q.column_id == text.to_string())
        .unwrap()
        .show_when =
        Some(serde_json::from_value(json!({"column_id":status,"values":["working"]})).unwrap());
    form.questions.push(
        serde_json::from_value(
            json!({"column_id":"$files:receipt","kind":"files","title":"Receipt","required":true}),
        )
        .unwrap(),
    );
    form.questions.push(serde_json::from_value(json!({"column_id":"$signature:person","kind":"signature","title":"Signature","required":true})).unwrap());
    let saved = client
        .save_board_form(
            f.board,
            &SaveVisualView::new(id, "Form".into(), 1, ViewKind::Form, settings.clone()),
        )
        .unwrap();
    assert_eq!(saved.revision, 2);
    let mut invalid = settings.clone();
    invalid.form.as_mut().unwrap().questions[0].required = false;
    assert!(
        matches!(client.save_board_form(f.board,&SaveVisualView::new(id,"Form".into(),2,ViewKind::Form,invalid)),Err(BoardFormError::Rejected{code,message}) if code=="VALIDATION" && message.contains("visible and required"))
    );
    let (file_id, signature_id, cell_file_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let answers:Vec<FormAnswerInput>=serde_json::from_value(json!([
        {"column_id":"$name","text":"Accepted intake"},{"column_id":status,"label_id":"working"},
        {"column_id":text,"text":"Initial text"},{"column_id":people,"people":[owner.to_string()]},
        {"column_id":date,"date":"2026-12-12"},{"column_id":number,"number_text":"12345678901234567890.1234567"},
        {"column_id":checkbox,"checked":true},{"column_id":dropdown,"label_ids":["first"]},
        {"column_id":timeline,"timeline_start":"2026-12-10","timeline_end":"2026-12-12"},
        {"column_id":files,"attachment_ids":[cell_file_id]},{"column_id":"$files:receipt","attachment_ids":[file_id]},
        {"column_id":"$signature:person","attachment_ids":[signature_id]}
    ])).unwrap();
    let submission = Uuid::new_v4();
    let input = SubmitBoardForm::new(2, submission, answers);
    let uploads = vec![
        BoardFormUpload::new(
            file_id,
            "receipt; \"quoted\".txt".into(),
            vec![0, 255, 1, 2],
        ),
        BoardFormUpload::new(
            signature_id,
            "signature.png".into(),
            b"\x89PNG\r\n\x1a\ncontent".to_vec(),
        ),
        BoardFormUpload::new(cell_file_id, "cell.txt".into(), b"cell file".to_vec()),
    ];
    let unchanged = |db: &mut postgres::Client| {
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM board_items WHERE board_id=$1",
                &[&f.board]
            )
            .unwrap()
            .get::<_, i64>(0),
            2
        );
        assert_eq!(
            db.query_one("SELECT count(*) FROM form_submissions", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
        assert_eq!(
            db.query_one("SELECT count(*) FROM column_files", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
    };
    let mut missing = input.clone();
    missing
        .answers
        .retain(|answer| answer.column_id != text.to_string());
    assert!(
        matches!(client.submit_board_form(f.board,id,&missing,&uploads),Err(BoardFormError::Rejected{code,message}) if code=="VALIDATION" && message.contains("required"))
    );
    unchanged(&mut db);
    assert!(
        matches!(client.submit_board_form(f.board,id,&input,&[]),Err(BoardFormError::Rejected{code,message}) if code=="VALIDATION" && message.contains("Reselect the files"))
    );
    unchanged(&mut db);
    let mut bad = input.clone();
    bad.answers
        .iter_mut()
        .find(|a| a.column_id == dropdown.to_string())
        .unwrap()
        .label_ids = Some(vec!["old".into()]);
    assert!(
        matches!(client.submit_board_form(f.board,id,&bad,&uploads),Err(BoardFormError::Rejected{code,..}) if code=="VALIDATION")
    );
    unchanged(&mut db);
    let recipe:boardcraft_board::automation::SaveInput=serde_json::from_value(json!({
        "id":Uuid::new_v4().to_string(),"expected_revision":0,"name":"Initial form snapshot","enabled":true,
        "definition":{"trigger":{"kind":"item_created"},"conditions":[{"column_id":number.to_string(),"operator":"is","value":"12345678901234567890.1234567"}],
            "actions":[{"kind":"change_status","column_id":status.to_string(),"value":"done"}]}
    })).unwrap();
    boardcraft_board::automation::save(&mut db, f.board, &recipe, owner).unwrap();
    let on_initial_text:boardcraft_board::automation::SaveInput=serde_json::from_value(json!({
        "id":Uuid::new_v4().to_string(),"expected_revision":0,"name":"Initial text once","enabled":true,
        "definition":{"trigger":{"kind":"column_changed","column_id":text.to_string()},
            "actions":[{"kind":"notify","recipient":"creator","title":"Initial text","message":"Created"}]}
    })).unwrap();
    boardcraft_board::automation::save(&mut db, f.board, &on_initial_text, owner).unwrap();
    let result = client
        .submit_board_form(f.board, id, &input, &uploads)
        .unwrap();
    assert_eq!(result.item_id, submission);
    assert_eq!(result.form_revision, 2);
    assert_eq!(
        db.query_one(
            "SELECT value FROM item_cells WHERE item_id=$1 AND column_id=$2",
            &[&submission, &status]
        )
        .unwrap()
        .get::<_, String>(0),
        "done"
    );
    assert_eq!(
        db.query_one(
            "SELECT number_value::text FROM item_cells WHERE item_id=$1 AND column_id=$2",
            &[&submission, &number]
        )
        .unwrap()
        .get::<_, String>(0),
        "12345678901234567890.1234567"
    );
    let page = client.read_item_files(f.board, submission, 0).unwrap();
    assert_eq!(page.column_id, None);
    assert_eq!(page.column_revision, None);
    assert_eq!(page.files.len(), 3);
    assert!(page.files.iter().all(|entry| entry.can_remove));
    assert!(
        page.files
            .iter()
            .any(|entry| entry.name == "receipt; \"quoted\".txt")
    );
    assert_eq!(
        client.read_item_file(f.board, submission, file_id).unwrap(),
        vec![0, 255, 1, 2]
    );
    assert_eq!(
        client
            .read_files(f.board, files, submission, 0)
            .unwrap()
            .files
            .len(),
        1
    );
    let nullable = db
        .query_one(
            "SELECT column_id,original_column_id FROM column_files WHERE id=$1",
            &[&file_id],
        )
        .unwrap();
    assert_eq!(nullable.get::<_, Option<Uuid>>(0), None);
    assert_eq!(nullable.get::<_, Option<Uuid>>(1), None);
    assert_eq!(
        client.submit_board_form(f.board, id, &input, &[]).unwrap(),
        result
    );
    let mut closed = settings.clone();
    let mut changed_uploads = uploads.clone();
    changed_uploads[0].content.push(9);
    assert!(
        matches!(client.submit_board_form(f.board,id,&input,&changed_uploads),Err(BoardFormError::Rejected{code,..}) if code=="CONFLICT")
    );
    closed.form.as_mut().unwrap().accept_responses = false;
    closed.form.as_mut().unwrap().success_title = "Later title".into();
    client
        .save_board_form(
            f.board,
            &SaveVisualView::new(id, "Form".into(), 2, ViewKind::Form, closed),
        )
        .unwrap();
    assert_eq!(
        client
            .submit_board_form(f.board, id, &input, &uploads)
            .unwrap(),
        result
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM automation_runs WHERE item_id=$1",
            &[&submission]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    let mut changed = input.clone();
    changed.answers[0].text = Some("Different response".into());
    assert!(
        matches!(client.submit_board_form(f.board,id,&changed,&[]),Err(BoardFormError::Rejected{code,..}) if code=="CONFLICT")
    );
    let mut fresh = input.clone();
    fresh.submission_id = Uuid::new_v4();
    fresh.expected_revision = 3;
    assert!(
        matches!(client.submit_board_form(f.board,id,&fresh,&uploads),Err(BoardFormError::Rejected{code,..}) if code=="INACTIVE")
    );
    let viewer = f.seed_account("form-viewer", "password", Role::Viewer);
    db.execute(
        "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2)",
        &[&workspace, &viewer],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&f.board, &viewer],
    )
    .unwrap();
    let viewer_token = sign_in(&f.schema.config, "form-viewer", "password").unwrap();
    let reader = EditClient::with_bearer(host.port, viewer_token.encoded()).unwrap();
    assert!(
        reader
            .read_item_files(f.board, submission, 0)
            .unwrap()
            .files
            .iter()
            .all(|file| !file.can_remove)
    );
    assert!(
        matches!(reader.submit_board_form(f.board,id,&input,&[]),Err(BoardFormError::Rejected{code,..}) if code=="ACCESS")
    );
    client
        .remove_item_file(f.board, submission, file_id, page.item_revision)
        .unwrap();
    assert_eq!(
        client
            .read_item_files(f.board, submission, 0)
            .unwrap()
            .files
            .len(),
        2
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1",
            &[&f.board]
        )
        .unwrap()
        .get::<_, i64>(0),
        3
    );
}

#[test]
fn charts_reports_keep_complete_memberships_metrics_and_canonical_previews() {
    use boardcraft_client::{
        ChartAggregationKind, ChartDateBucket, ChartWidgetDefinition, ChartWidgetKind, EditClient,
        EditError, SaveVisualView, ViewKind, ViewSettings, ViewValidation, VisualQuery,
    };
    let f = Fixture::with_titles(["Alpha", "Bravo"]);
    let owner = f.seed_account("charts-owner", "password", Role::Owner);
    let member = f.seed_account("charts-member", "password", Role::Member);
    f.set_creator(owner);
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "charts-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Charts',0,true,false)",&[&workspace,&owner]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Charts',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    db.execute("INSERT INTO personal_profiles(account_id,time_zone,week_start) VALUES($1,'America/Los_Angeles','sunday')",&[&owner]).unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    let (number, people, date, timeline, location, formula) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    for (id, kind, position) in [
        (number, "number", 1_i64),
        (people, "people", 2),
        (date, "date", 3),
        (timeline, "timeline", 4),
        (location, "location", 5),
        (formula, "formula", 6),
    ] {
        db.execute("INSERT INTO board_columns(id,board_id,title,kind,position,formula_expression) VALUES($1,$2,$3,$3,$4,CASE WHEN $3='formula' THEN '0' END)",&[&id,&f.board,&kind,&position]).unwrap();
    }
    db.execute(
        "UPDATE board_columns SET formula_expression=$2 WHERE id=$1",
        &[&formula, &format!("{{{number}}} * 2")],
    )
    .unwrap();
    let ids = [
        FIRST,
        SECOND,
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    ];
    for (position, id) in ids.iter().enumerate().skip(2) {
        db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'main',$3,$4)",&[id,&f.board,&format!("Item {position}"),&(position as i64)]).unwrap();
    }
    for (index, id) in ids.iter().enumerate() {
        if let Some(value) = ["-10.5", "0", "20.25", "100"].get(index) {
            db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,number_value) VALUES($1,$2,$3,'number',1,$4::text::numeric)",&[&f.board,&number,id,value]).unwrap();
        }
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,people) VALUES($1,$2,$3,'people',1,$4)",&[&f.board,&people,id,&vec![owner.to_string(),member.to_string(),owner.to_string()]]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,'working')",&[&f.board,&status,&FIRST]).unwrap();
    db.execute(
        "UPDATE status_labels SET color='#df8800' WHERE column_id=$1 AND key='working'",
        &[&status],
    )
    .unwrap();
    let initial: ChartWidgetDefinition = serde_json::from_value(
        json!({"id":"chart","name":"Chart","kind":"bar","breakdown_column_id":status}),
    )
    .unwrap();
    let mut settings = ViewSettings::default();
    settings.chart_widgets = vec![initial.clone()];
    let id = Uuid::new_v4();
    let saved = client
        .save_visual_view(
            f.board,
            &SaveVisualView::new(id, "Chart".into(), 0, ViewKind::Charts, settings.clone()),
        )
        .unwrap();
    assert_eq!(
        saved.settings.as_ref().unwrap().chart_widgets,
        settings.chart_widgets
    );
    let before_report: String = db
        .query_one("SELECT CURRENT_TIMESTAMP::text", &[])
        .unwrap()
        .get(0);
    let baseline = client
        .read_chart_report(f.board, id, &VisualQuery::saved())
        .unwrap();
    assert_eq!(baseline.saved_view, saved);
    assert_eq!(baseline.time_zone, "Australia/Brisbane");
    assert!(baseline.evaluated_at.ends_with("+10:00"));
    let timestamp_checks = db
        .query_one(
            "SELECT $1::text::timestamptz AT TIME ZONE $2 = left($1::text,26)::timestamp,
             $1::text::timestamptz BETWEEN $3::text::timestamptz AND CURRENT_TIMESTAMP",
            &[&baseline.evaluated_at, &baseline.time_zone, &before_report],
        )
        .unwrap();
    assert!(
        timestamp_checks.get::<_, bool>(0),
        "Report clock must match its declared zone."
    );
    assert!(
        timestamp_checks.get::<_, bool>(1),
        "Offset timestamp must preserve the captured instant."
    );
    assert!(baseline.policy.contains("complete matching active board"));
    assert_eq!(
        (
            baseline.widgets[0].matched_items,
            baseline.widgets[0].plotted_items,
            baseline.widgets[0].total
        ),
        (5, 1, 1.0)
    );
    assert_eq!(baseline.widgets[0].series[0].points[0].color, "#df8800");
    let viewer = f.seed_account("charts-viewer", "password", Role::Viewer);
    for actor in [member, viewer] {
        db.execute(
            "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2)",
            &[&workspace, &actor],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&f.board, &actor],
        )
        .unwrap();
    }
    for login in ["charts-member", "charts-viewer"] {
        let other_token = sign_in(&f.schema.config, login, "password").unwrap();
        let other = EditClient::with_bearer(host.port, other_token.encoded()).unwrap();
        assert_eq!(
            other
                .read_chart_report(f.board, id, &VisualQuery::saved())
                .unwrap()
                .saved_view,
            saved
        );
        assert_eq!(
            other.save_visual_view(
                f.board,
                &SaveVisualView::new(
                    id,
                    "Forbidden".into(),
                    1,
                    ViewKind::Charts,
                    settings.clone()
                )
            ),
            Err(EditError::PermissionDenied)
        );
    }
    let mut preview = settings.clone();
    preview.chart_widgets[0].include_empty = true;
    let full = client
        .read_chart_report(f.board, id, &VisualQuery::preview(preview.clone()))
        .unwrap();
    assert_eq!(full.saved_view, saved);
    assert_eq!(full.widgets[0].total, 5.0);
    assert_eq!(full.widgets[0].series[0].points[1].label, "Empty");
    assert_eq!(full.widgets[0].series[0].points[1].value, 4.0);
    assert!(
        !client
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .iter()
            .find(|view| view.id == id)
            .unwrap()
            .settings
            .as_ref()
            .unwrap()
            .chart_widgets[0]
            .include_empty
    );
    let peer = client
        .save_visual_view(
            f.board,
            &SaveVisualView::new(
                id,
                "Accepted peer".into(),
                1,
                ViewKind::Charts,
                settings.clone(),
            ),
        )
        .unwrap();
    let refreshed = client
        .read_chart_report(f.board, id, &VisualQuery::preview(preview))
        .unwrap();
    assert_eq!(refreshed.saved_view, peer);
    assert_eq!(refreshed.view_revision, 2);
    assert_eq!(refreshed.widgets[0].total, 5.0);
    assert_eq!(
        client.save_visual_view(
            f.board,
            &SaveVisualView::new(id, "Stale".into(), 1, ViewKind::Charts, settings.clone())
        ),
        Err(EditError::Conflict)
    );
    let retried = client
        .save_visual_view(
            f.board,
            &SaveVisualView::new(
                id,
                "Lost create".into(),
                0,
                ViewKind::Charts,
                settings.clone(),
            ),
        )
        .unwrap();
    assert_eq!(retried, peer);
    for (index, item) in ids.iter().enumerate().skip(1) {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,$4)",&[&f.board,&status,item,&if index<3 {"working"}else{"done"}]).unwrap();
    }
    let mut widgets = Vec::new();
    for aggregation in [
        ChartAggregationKind::Count,
        ChartAggregationKind::Sum,
        ChartAggregationKind::Average,
        ChartAggregationKind::Min,
        ChartAggregationKind::Max,
        ChartAggregationKind::Median,
    ] {
        let mut definition = initial.clone();
        definition.id = format!("{aggregation:?}");
        definition.aggregation = aggregation;
        definition.value_column_id =
            (aggregation != ChartAggregationKind::Count).then(|| number.to_string());
        widgets.push(definition);
    }
    settings.chart_widgets = widgets;
    let metrics = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    for (widget, expected) in metrics
        .widgets
        .iter()
        .zip([5.0, 109.75, 27.4375, -10.5, 100.0, 10.125])
    {
        assert!(widget.issues.is_empty(), "{:?}", widget.issues);
        assert!((widget.total - expected).abs() < 1e-8);
        assert_eq!(widget.matched_items, 5);
        assert_eq!(
            widget.plotted_items,
            if widget.id == "Count" { 5 } else { 4 }
        );
    }
    let mut memberships = initial.clone();
    memberships.breakdown_column_id = Some(people.to_string());
    memberships.aggregation = ChartAggregationKind::Sum;
    memberships.value_column_id = Some(number.to_string());
    settings.chart_widgets = vec![memberships.clone()];
    let report = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(report.widgets[0].total, 219.5);
    assert_eq!(report.widgets[0].plotted_items, 4);
    assert_eq!(report.widgets[0].series[0].points.len(), 2);
    memberships.breakdown_column_id = Some(status.to_string());
    memberships.stack_column_id = Some(people.to_string());
    settings.chart_widgets = vec![memberships.clone()];
    let stacked = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(stacked.widgets[0].series.len(), 2);
    assert_eq!(stacked.widgets[0].total, 219.5);
    memberships.kind = ChartWidgetKind::Number;
    memberships.value_column_id = Some(formula.to_string());
    settings.chart_widgets = vec![memberships.clone()];
    let calculated = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(calculated.widgets[0].total, 219.5); // Missing Number formula input is zero.
    let child = Uuid::new_v4();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id) VALUES($1,$2,'main','Child',9,$3)",&[&child,&f.board,&FIRST]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,number_value) VALUES($1,$2,$3,'number',1,7)",&[&f.board,&number,&child]).unwrap();
    memberships.include_subitems = true;
    settings.chart_widgets = vec![memberships.clone()];
    assert_eq!(
        client
            .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
            .unwrap()
            .widgets[0]
            .total,
        233.5
    );
    db.execute(
        "UPDATE board_columns SET formula_scope=1 WHERE id=$1",
        &[&formula],
    )
    .unwrap();
    let scoped = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(scoped.widgets[0].total, 219.5);
    assert!(scoped.widgets[0].issues[0].contains("1 items"));
    db.execute("UPDATE board_items SET state=1 WHERE id=$1", &[&FIRST])
        .unwrap();
    assert_eq!(
        client
            .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
            .unwrap()
            .widgets[0]
            .matched_items,
        4
    );
    db.execute("UPDATE board_items SET state=0 WHERE id=$1", &[&FIRST])
        .unwrap();
    for (item, value) in [
        (FIRST, "2024-12-29"),
        (SECOND, "2024-12-30"),
        (ids[2], "2025-01-01"),
        (ids[3], "2025-04-01"),
    ] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value,time_value) VALUES($1,$2,$3,'date',1,$4::text::date,'23:59')",&[&f.board,&date,&item,&value]).unwrap();
    }
    for (bucket, keys) in [
        (
            ChartDateBucket::Day,
            vec!["", "2024-12-29", "2024-12-30", "2025-01-01", "2025-04-01"],
        ),
        (
            ChartDateBucket::Week,
            vec!["", "2024-12-23", "2024-12-30", "2025-03-31"],
        ),
        (
            ChartDateBucket::Month,
            vec!["", "2024-12-01", "2025-01-01", "2025-04-01"],
        ),
        (
            ChartDateBucket::Quarter,
            vec!["", "2024-10-01", "2025-01-01", "2025-04-01"],
        ),
        (ChartDateBucket::Year, vec!["", "2024-01-01", "2025-01-01"]),
    ] {
        let mut definition = initial.clone();
        definition.breakdown_column_id = None;
        definition.date_column_id = Some(date.to_string());
        definition.date_bucket = bucket;
        definition.include_empty = true;
        settings.chart_widgets = vec![definition];
        let report = client
            .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
            .unwrap();
        assert_eq!(
            report.widgets[0].series[0]
                .points
                .iter()
                .map(|point| point.key.as_str())
                .collect::<Vec<_>>(),
            keys
        );
        assert_eq!(report.widgets[0].series[0].points[0].label, "No Date");
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,timeline_start,timeline_end) VALUES($1,$2,$3,'timeline',1,'2026-11-30','2026-12-04')",&[&f.board,&timeline,&FIRST]).unwrap();
    settings.chart_widgets[0].date_column_id = Some(timeline.to_string());
    settings.chart_widgets[0].date_bucket = ChartDateBucket::Day;
    let report = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(report.widgets[0].series[0].points[1].key, "2026-11-30");
    db.execute(
        "UPDATE board_columns SET formula_expression=$2 WHERE id=$1",
        &[&formula, &format!("DAYS(TODAY(), {{{date}}}) + 1")],
    )
    .unwrap();
    db.execute("UPDATE item_cells SET date_value=(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date WHERE item_id=$1 AND column_id=$2",&[&FIRST,&date]).unwrap();
    let mut today_settings = ViewSettings::default();
    let relative =
        serde_json::from_value(json!({"column_id":date,"relative_date":"today"})).unwrap();
    today_settings.filters = vec![relative];
    today_settings.chart_widgets = vec![memberships.clone()];
    let today_report = client
        .read_chart_report(f.board, id, &VisualQuery::preview(today_settings))
        .unwrap();
    assert_eq!(today_report.widgets[0].total, 1.0);
    assert_eq!(today_report.widgets[0].matched_items, 1);
    settings.chart_widgets = vec![memberships.clone()];
    let missing_date = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(missing_date.widgets[0].plotted_items, 4);
    assert!(missing_date.widgets[0].issues[0].contains("2 items")); // Missing parent and child Date.
    db.execute(
        "UPDATE board_columns SET formula_expression='1 / 0' WHERE id=$1",
        &[&formula],
    )
    .unwrap();
    let failed = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(failed.widgets[0].total, 0.0);
    assert!(failed.widgets[0].series.is_empty());
    db.execute(
        "UPDATE board_columns SET formula_expression=$2 WHERE id=$1",
        &[&formula, &format!("{{{number}}} * 2")],
    )
    .unwrap();
    let map: ChartWidgetDefinition = serde_json::from_value(
        json!({"id":"map","name":"Map","kind":"map","breakdown_column_id":location}),
    )
    .unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,location_address,location_latitude,location_longitude) VALUES($1,$2,$3,'location',1,'Brisbane','-27.47','153.02')",&[&f.board,&location,&FIRST]).unwrap();
    settings.chart_widgets = vec![map.clone()];
    let mapped = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(mapped.widgets[0].total, 1.0);
    assert_eq!(
        mapped.widgets[0].map_points.as_ref().unwrap()[0].name,
        "Alpha"
    );
    let derived = boardcraft_client::MapReport::from_chart(&mapped, &mapped.widgets[0]);
    assert_eq!(derived.view_id, id);
    assert_eq!(derived.points.len(), 1);
    let mut invalid = map.clone();
    invalid.include_empty = true;
    settings.chart_widgets = vec![invalid];
    assert_eq!(
        client.read_chart_report(f.board, id, &VisualQuery::preview(settings.clone())),
        Err(EditError::ViewValidation(ViewValidation::ChartMap))
    );
    settings.chart_widgets = vec![initial.clone(), initial.clone()];
    assert_eq!(
        client.save_visual_view(
            f.board,
            &SaveVisualView::new(
                id,
                "Duplicate".into(),
                2,
                ViewKind::Charts,
                settings.clone()
            )
        ),
        Err(EditError::ViewValidation(ViewValidation::ChartWidget))
    );
    db.execute("UPDATE board_columns SET state=2 WHERE id=$1", &[&status])
        .unwrap();
    let unavailable = client
        .read_chart_report(f.board, id, &VisualQuery::saved())
        .unwrap();
    assert!(unavailable.widgets[0].series.is_empty());
    assert!(!unavailable.widgets[0].issues.is_empty());
    db.execute("UPDATE board_columns SET state=0 WHERE id=$1", &[&status])
        .unwrap();
    // Regular SQL aggregates cover the full board beyond the visual census boundary.
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) SELECT gen_random_uuid(),$1,'main','Bulk',generate_series(10,50010)",&[&f.board]).unwrap();
    let mut count = initial;
    count.kind = ChartWidgetKind::Number;
    count.breakdown_column_id = None;
    settings.chart_widgets = vec![count];
    let complete = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(complete.widgets[0].matched_items, 50006);
    assert_eq!(complete.widgets[0].total, 50006.0);
    memberships.include_subitems = false;
    settings.chart_widgets = vec![memberships.clone()];
    let capped = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert!(capped.widgets[0].series.is_empty());
    assert_eq!(capped.widgets[0].total, 0.0);
    assert!(capped.widgets[0].issues[0].contains("10,000"));
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,number_value) SELECT board_id,$2,id,'number',1,1 FROM board_items WHERE board_id=$1 AND title='Bulk' ORDER BY position,id LIMIT 10000",&[&f.board,&number]).unwrap();
    settings.search = "Bulk".into();
    settings.filters = vec![
        serde_json::from_value(json!({"column_id":number,"operator":"is_not_empty"})).unwrap(),
    ];
    let exact = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert!(
        exact.widgets[0].issues.is_empty(),
        "{:?}",
        exact.widgets[0].issues
    );
    assert_eq!(exact.widgets[0].matched_items, 10000);
    assert_eq!(exact.widgets[0].total, 20000.0);
    let mut references = vec![number];
    for index in 0..24_i64 {
        let dependency = Uuid::new_v4();
        db.execute("INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Dependency','number',$3)",&[&dependency,&f.board,&(index+7)]).unwrap();
        references.push(dependency);
    }
    let expression = references
        .iter()
        .map(|id| format!("{{{id}}}"))
        .collect::<Vec<_>>()
        .join("+");
    db.execute(
        "UPDATE board_columns SET formula_expression=$2 WHERE id=$1",
        &[&formula, &expression],
    )
    .unwrap();
    let dependency_cap = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert!(dependency_cap.widgets[0].series.is_empty());
    assert!(dependency_cap.widgets[0].issues[0].contains("250,000 dependency"));
    settings = ViewSettings::default();
    settings.chart_widgets = vec![map];
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,location_address,location_latitude,location_longitude) SELECT board_id,$2,id,'location',1,'Stored','0','0' FROM board_items WHERE board_id=$1 AND title='Bulk' ORDER BY position,id LIMIT 10000",&[&f.board,&location]).unwrap();
    let map_cap = client
        .read_chart_report(f.board, id, &VisualQuery::preview(settings.clone()))
        .unwrap();
    assert_eq!(map_cap.widgets[0].matched_items, 50006);
    assert_eq!(map_cap.widgets[0].total, 0.0);
    assert!(map_cap.widgets[0].map_points.as_ref().unwrap().is_empty());
    assert!(map_cap.widgets[0].issues[0].contains("10,000"));
    settings.search = "Alpha".into();
    assert_eq!(
        client
            .read_chart_report(f.board, id, &VisualQuery::preview(settings))
            .unwrap()
            .widgets[0]
            .total,
        1.0
    );
}

#[test]
fn interval_visual_reports_share_complete_census_and_canonical_date_settings() {
    use boardcraft_client::{
        EditClient, EditError, SaveVisualView, ViewKind, ViewSettings, ViewValidation, VisualQuery,
    };
    let f = Fixture::with_titles(["Starts before month", "Ends after month"]);
    let owner = f.seed_account("interval-owner", "password", Role::Owner);
    f.set_creator(owner);
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "interval-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Intervals',0,true,false)",&[&workspace,&owner]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Intervals',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let (start, end, timeline) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    for (id, title, kind, position) in [
        (start, "Starts", "date", 1_i64),
        (end, "Ends", "date", 2),
        (timeline, "Interval", "timeline", 3),
    ] {
        db.execute(
            "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,$3,$4,$5)",
            &[&id, &f.board, &title, &kind, &position],
        )
        .unwrap();
    }
    let reversed = Uuid::new_v4();
    let missing_start = Uuid::new_v4();
    let missing_end = Uuid::new_v4();
    let outside = Uuid::new_v4();
    for (id, title, position) in [
        (reversed, "Reversed", 2_i64),
        (missing_start, "Missing start", 3),
        (missing_end, "Missing end", 4),
        (outside, "Outside month", 5),
    ] {
        db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'main',$3,$4)",&[&id,&f.board,&title,&position]).unwrap();
    }
    for (item, column, date) in [
        (FIRST, start, "2024-01-30"),
        (FIRST, end, "2024-02-02"),
        (SECOND, start, "2024-02-29"),
        (SECOND, end, "2024-03-02"),
        (reversed, start, "2024-02-15"),
        (reversed, end, "2024-02-14"),
        (missing_start, end, "2024-02-10"),
        (missing_end, start, "2024-02-20"),
        (outside, start, "2024-03-01"),
        (outside, end, "2024-03-03"),
    ] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value,time_value) VALUES($1,$2,$3,'date',1,$4::text::date,'23:45:00')",&[&f.board,&column,&item,&date]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,timeline_start,timeline_end) VALUES($1,$2,$3,'timeline',1,'2024-02-11','2024-02-14')",&[&f.board,&timeline,&FIRST]).unwrap();
    let mut settings = ViewSettings::default();
    settings.date_column_id = Some(start);
    settings.end_date_column_id = Some(end);
    let mut baseline = None;
    let mut accepted_views = Vec::new();
    for (kind, name) in [(ViewKind::Timeline, "Timeline"), (ViewKind::Gantt, "Gantt")] {
        let missing = SaveVisualView::new(
            Uuid::new_v4(),
            name.into(),
            0,
            kind,
            ViewSettings::default(),
        );
        assert_eq!(
            client.save_visual_view(f.board, &missing),
            Err(EditError::ViewValidation(ViewValidation::DateColumn))
        );
        let mut noted = missing;
        noted.settings.configuration_note = Some("Review imported dates.".into());
        let noted = client.save_visual_view(f.board, &noted).unwrap();
        let setup = client
            .read_visual_report(f.board, noted.id, &VisualQuery::saved())
            .unwrap();
        let canonical = client
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .into_iter()
            .find(|view| view.id == noted.id)
            .unwrap();
        assert_eq!(setup.saved_view, canonical);
        assert_eq!(
            (
                setup.saved_view.revision,
                setup.saved_view.settings.as_ref()
            ),
            (noted.revision, noted.settings.as_ref())
        );
        assert!(
            setup
                .saved_view
                .issues
                .iter()
                .any(|issue| issue.contains("Choose a Date or Timeline"))
        );
        assert!(setup.cards.is_empty() && !setup.issues.is_empty());
        let draft = SaveVisualView::new(Uuid::new_v4(), name.into(), 0, kind, settings.clone());
        let saved = client.save_visual_view(f.board, &draft).unwrap();
        let report = client
            .read_visual_report(f.board, saved.id, &VisualQuery::saved())
            .unwrap();
        assert_eq!(report.saved_view, saved);
        assert_eq!(report.saved_view.kind, kind);
        assert_eq!(report.view_revision, saved.revision);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert!(report.lanes.is_empty());
        assert_eq!(report.matched_items, 6);
        assert_eq!(
            report.cards.len(),
            6,
            "the backend never sends a month-clipped census"
        );
        assert!(report.cards.iter().any(|card| card.id == outside));
        let first = report.cards.iter().find(|card| card.id == FIRST).unwrap();
        assert_eq!(first.start_date.as_deref(), Some("2024-01-30"));
        assert_eq!(first.end_date.as_deref(), Some("2024-02-02"));
        let reversed = report
            .cards
            .iter()
            .find(|card| card.id == reversed)
            .unwrap();
        assert_eq!(reversed.start_date.as_deref(), Some("2024-02-15"));
        assert_eq!(reversed.end_date.as_deref(), Some("2024-02-14"));
        assert!(
            report
                .cards
                .iter()
                .find(|card| card.id == missing_start)
                .unwrap()
                .start_date
                .is_none()
        );
        assert!(
            report
                .cards
                .iter()
                .find(|card| card.id == missing_end)
                .unwrap()
                .end_date
                .is_none()
        );
        if let Some(previous) = &baseline {
            assert_eq!(
                &report.cards, previous,
                "both kinds use the same date rules and order"
            );
        } else {
            baseline = Some(report.cards.clone());
        }
        let mut preview = settings.clone();
        preview.date_column_id = Some(timeline);
        preview.search = "Starts before".into();
        let projected = client
            .read_visual_report(f.board, saved.id, &VisualQuery::preview(preview))
            .unwrap();
        assert_eq!(projected.saved_view, saved);
        assert_eq!(projected.cards.len(), 1);
        assert_eq!(projected.cards[0].start_date.as_deref(), Some("2024-02-11"));
        assert_eq!(projected.cards[0].end_date.as_deref(), Some("2024-02-14"));
        let mut peer = draft.clone();
        peer.expected_revision = saved.revision;
        peer.settings.end_date_column_id = None;
        let latest = client.save_visual_view(f.board, &peer).unwrap();
        assert_eq!(
            client.save_visual_view(f.board, &peer),
            Err(EditError::Conflict)
        );
        let refreshed = client
            .read_visual_report(f.board, saved.id, &VisualQuery::saved())
            .unwrap();
        assert_eq!(refreshed.saved_view, latest);
        assert_eq!(refreshed.view_revision, latest.revision);
        assert!(refreshed.cards.iter().all(|card| card.end_date.is_none()));
        assert_eq!(client.save_visual_view(f.board, &draft).unwrap(), latest);
        accepted_views.push(latest);
    }
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) SELECT gen_random_uuid(),$1,'main','Overflow interval',generate_series(6,50006)",&[&f.board]).unwrap();
    for saved in accepted_views {
        let capped = client
            .read_visual_report(f.board, saved.id, &VisualQuery::saved())
            .unwrap();
        assert_eq!(capped.saved_view, saved);
        assert_eq!(capped.matched_items, 50_007);
        assert!(capped.cards.is_empty() && !capped.issues.is_empty());
    }
}

#[test]
fn calendar_visual_reports_keep_raw_dates_colors_and_personal_calendar_context() {
    use boardcraft_client::{
        EditClient, EditError, SaveVisualView, UserWeekStart, ViewKind, ViewSettings, ViewSort,
        ViewSortDirection, ViewValidation, VisualQuery,
    };
    let f = Fixture::with_titles(["Alpha", "Missing end"]);
    let owner = f.seed_account("calendar-owner", "password", Role::Owner);
    f.set_creator(owner);
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "calendar-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Calendar',0,true,false)",&[&workspace,&owner]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Calendar',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    db.execute("INSERT INTO personal_profiles(account_id,time_zone,week_start) VALUES($1,'America/Los_Angeles','sunday')",&[&owner]).unwrap();
    let early_today: String = db
        .query_one(
            "SELECT to_char(CURRENT_TIMESTAMP AT TIME ZONE 'America/Los_Angeles','YYYY-MM-DD')",
            &[],
        )
        .unwrap()
        .get(0);
    let early_columns = client.read_columns(f.board).unwrap();
    assert_eq!(
        early_columns.user_presentation.calendar_today(),
        Some(early_today.as_str())
    );
    assert_eq!(
        early_columns.user_presentation.calendar_week_start(),
        Some(UserWeekStart::Sunday)
    );
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"calendar-owner","password":"password"}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let web_headers = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie),
        ("Boardcraft-Web", binding.as_str()),
    ];
    let columns_call =
        boardcraft_client::gql::translate("GET", &format!("/navigation/columns/{}", f.board), None)
            .unwrap();
    assert!(columns_call.document.contains("calendarToday"));
    assert!(columns_call.document.contains("calendarWeekStart"));
    let columns_request =
        json!({"query":columns_call.document,"variables":columns_call.variables}).to_string();
    let early_web_reply = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &web_headers,
        &columns_request,
    );
    assert_eq!(early_web_reply.status, 200);
    let (early_web, _) = boardcraft_client::gql::decode::<boardcraft_client::ColumnTable>(
        &columns_call,
        &json_body(&early_web_reply),
    )
    .unwrap();
    let early_web = early_web.checked().unwrap();
    assert_eq!(early_web.actor_id, owner);
    assert_eq!(early_web.user_presentation, early_columns.user_presentation);
    assert_eq!(
        early_web.user_presentation.calendar_week_start(),
        Some(UserWeekStart::Sunday)
    );
    let (start, end, timeline) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    for (id, title, kind, position) in [
        (start, "Starts", "date", 1_i64),
        (end, "Ends", "date", 2),
        (timeline, "Interval", "timeline", 3),
    ] {
        db.execute(
            "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,$3,$4,$5)",
            &[&id, &f.board, &title, &kind, &position],
        )
        .unwrap();
    }
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    let reversed = Uuid::new_v4();
    let missing_start = Uuid::new_v4();
    let child = Uuid::new_v4();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$3,'main','Reversed',2),($2,$3,'main','Missing start',3)",&[&reversed,&missing_start,&f.board]).unwrap();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id) VALUES($1,$2,'main','Child',4,$3)",&[&child,&f.board,&FIRST]).unwrap();
    for (item, column, date, clock) in [
        (FIRST, start, "2026-12-10", "23:45:00"),
        (FIRST, end, "2026-12-12", "00:00:00"),
        (SECOND, start, "2026-12-11", "01:00:00"),
        (reversed, start, "2026-12-20", "12:00:00"),
        (reversed, end, "2026-12-19", "13:00:00"),
        (missing_start, end, "2026-12-22", "00:00:00"),
        (child, start, "2026-12-11", "00:00:00"),
    ] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value,time_value) VALUES($1,$2,$3,'date',1,$4::text::date,$5::text::time)",&[&f.board,&column,&item,&date,&clock]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,timeline_start,timeline_end) VALUES($1,$2,$3,'timeline',1,'2026-11-30','2026-12-02')",&[&f.board,&timeline,&FIRST]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,'working')",&[&f.board,&status,&FIRST]).unwrap();
    db.execute(
        "UPDATE board_groups SET colour='#123456' WHERE board_id=$1 AND id='main'",
        &[&f.board],
    )
    .unwrap();
    db.execute(
        "UPDATE status_labels SET color='#fdab3d' WHERE column_id=$1 AND key='working'",
        &[&status],
    )
    .unwrap();
    let rejected_id = Uuid::new_v4();
    let missing = SaveVisualView::new(
        rejected_id,
        "Calendar".into(),
        0,
        ViewKind::Calendar,
        ViewSettings::default(),
    );
    assert_eq!(
        client.save_visual_view(f.board, &missing),
        Err(EditError::ViewValidation(ViewValidation::DateColumn))
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM saved_views WHERE id=$1",
            &[&rejected_id]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    let mut noted = missing.clone();
    noted.settings.configuration_note = Some("Review imported date configuration.".into());
    let noted = client.save_visual_view(f.board, &noted).unwrap();
    let setup = client
        .read_visual_report(f.board, noted.id, &VisualQuery::saved())
        .unwrap();
    assert!(setup.cards.is_empty() && !setup.issues.is_empty());
    let canonical = client
        .read_view_catalog(f.board)
        .unwrap()
        .views
        .into_iter()
        .find(|view| view.id == noted.id)
        .unwrap();
    assert_eq!(setup.saved_view, canonical);
    assert_eq!(
        (
            setup.saved_view.revision,
            setup.saved_view.settings.as_ref()
        ),
        (noted.revision, noted.settings.as_ref())
    );
    assert!(
        setup
            .saved_view
            .issues
            .iter()
            .any(|issue| issue.contains("Choose a Date or Timeline"))
    );
    let mut invalid = SaveVisualView::new(
        Uuid::new_v4(),
        "End only".into(),
        0,
        ViewKind::Calendar,
        ViewSettings::default(),
    );
    invalid.settings.end_date_column_id = Some(end);
    invalid.settings.configuration_note = Some("Imported".into());
    assert_eq!(
        client.save_visual_view(f.board, &invalid),
        Err(EditError::ViewValidation(ViewValidation::EndDate))
    );
    invalid.settings.date_column_id = Some(status);
    assert_eq!(
        client.save_visual_view(f.board, &invalid),
        Err(EditError::ViewValidation(ViewValidation::DateColumn))
    );
    let mut settings = ViewSettings::default();
    settings.date_column_id = Some(start);
    settings.end_date_column_id = Some(end);
    settings.status_column_id = Some(status);
    settings.sorts = vec![ViewSort::new("$name")];
    let id = Uuid::new_v4();
    let draft = SaveVisualView::new(id, "Dates".into(), 0, ViewKind::Calendar, settings.clone());
    let saved = client.save_visual_view(f.board, &draft).unwrap();
    assert_eq!(saved.kind, ViewKind::Calendar);
    assert_eq!(saved.settings.as_ref().unwrap().group_by_column_id, None);
    let report = client
        .read_visual_report(f.board, id, &VisualQuery::saved())
        .unwrap();
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(report.saved_view, saved);
    assert_eq!(report.saved_view.revision, report.view_revision);
    assert_eq!(report.matched_items, 4);
    assert_eq!(report.cards.len(), 4);
    assert!(report.lanes.is_empty());
    assert_eq!(report.time_zone, "America/Los_Angeles");
    assert_eq!(report.week_start, UserWeekStart::Sunday);
    let today: String = db
        .query_one(
            "SELECT to_char(CURRENT_TIMESTAMP AT TIME ZONE 'America/Los_Angeles','YYYY-MM-DD')",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(report.today, today);
    assert_eq!(
        early_columns.user_presentation.calendar_today(),
        Some(report.today.as_str())
    );
    assert_eq!(
        early_web.user_presentation.calendar_today(),
        Some(report.today.as_str())
    );
    assert_eq!(
        early_columns.user_presentation.calendar_week_start(),
        Some(report.week_start)
    );
    assert_eq!(
        early_web.user_presentation.calendar_week_start(),
        Some(report.week_start)
    );
    let first = report.cards.iter().find(|card| card.id == FIRST).unwrap();
    assert_eq!(first.start_date.as_deref(), Some("2026-12-10"));
    assert_eq!(first.end_date.as_deref(), Some("2026-12-12"));
    assert_eq!(first.color, "#fdab3d");
    let second = report.cards.iter().find(|card| card.id == SECOND).unwrap();
    assert_eq!(second.start_date.as_deref(), Some("2026-12-11"));
    assert_eq!(second.end_date, None);
    assert_eq!(second.color, "#123456");
    let mut group_colors = settings.clone();
    group_colors.status_column_id = None;
    let group_colors = client
        .read_visual_report(f.board, id, &VisualQuery::preview(group_colors))
        .unwrap();
    assert!(
        group_colors
            .cards
            .iter()
            .all(|card| card.color == "#123456")
    );
    let reversed_card = report
        .cards
        .iter()
        .find(|card| card.id == reversed)
        .unwrap();
    assert_eq!(reversed_card.start_date.as_deref(), Some("2026-12-20"));
    assert_eq!(reversed_card.end_date.as_deref(), Some("2026-12-19"));
    let unscheduled = report
        .cards
        .iter()
        .find(|card| card.id == missing_start)
        .unwrap();
    assert!(unscheduled.start_date.is_none());
    assert_eq!(unscheduled.end_date.as_deref(), Some("2026-12-22"));
    let mut preview = settings.clone();
    preview.search = "Alpha".into();
    preview.hidden_column_ids = vec![start.to_string()];
    let filtered = client
        .read_visual_report(f.board, id, &VisualQuery::preview(preview))
        .unwrap();
    assert_eq!(filtered.matched_items, 1);
    assert_eq!(
        filtered.saved_view, saved,
        "a personal preview returns canonical settings, never its preview"
    );
    assert_eq!(filtered.cards[0].start_date, first.start_date);
    assert_eq!(
        client
            .read_visual_report(f.board, id, &VisualQuery::saved())
            .unwrap()
            .matched_items,
        4
    );
    let mut interval = settings.clone();
    interval.date_column_id = Some(timeline);
    let intervals = client
        .read_visual_report(f.board, id, &VisualQuery::preview(interval))
        .unwrap();
    let first_interval = intervals
        .cards
        .iter()
        .find(|card| card.id == FIRST)
        .unwrap();
    assert_eq!(first_interval.start_date.as_deref(), Some("2026-11-30"));
    assert_eq!(first_interval.end_date.as_deref(), Some("2026-12-02"));
    let mut imported_end = settings.clone();
    imported_end.end_date_column_id = Some(timeline);
    let imported = client
        .read_visual_report(f.board, id, &VisualQuery::preview(imported_end))
        .unwrap();
    assert_eq!(
        imported
            .cards
            .iter()
            .find(|card| card.id == FIRST)
            .unwrap()
            .end_date
            .as_deref(),
        Some("2026-11-30")
    );
    let mut updated = draft.clone();
    updated.expected_revision = saved.revision;
    updated.settings.sorts[0].direction = ViewSortDirection::Desc;
    let accepted = client.save_visual_view(f.board, &updated).unwrap();
    assert_eq!(accepted.revision, 2);
    assert_eq!(
        client.save_visual_view(f.board, &updated),
        Err(EditError::Conflict)
    );
    assert_eq!(client.save_visual_view(f.board, &draft).unwrap(), accepted);
    let peer = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let mut peer_draft = updated.clone();
    peer_draft.name = "Peer configured".into();
    peer_draft.expected_revision = accepted.revision;
    peer_draft.settings.date_column_id = Some(timeline);
    let peer_saved = peer.save_visual_view(f.board, &peer_draft).unwrap();
    let refreshed = client
        .read_visual_report(f.board, id, &VisualQuery::saved())
        .unwrap();
    assert_eq!(refreshed.saved_view, peer_saved);
    assert_eq!(refreshed.view_revision, peer_saved.revision);
    assert_eq!(
        refreshed
            .saved_view
            .settings
            .as_ref()
            .unwrap()
            .date_column_id,
        Some(timeline)
    );
    assert_eq!(
        refreshed
            .cards
            .iter()
            .find(|card| card.id == FIRST)
            .unwrap()
            .start_date
            .as_deref(),
        Some("2026-11-30")
    );
    let mut retained_preview = settings.clone();
    retained_preview.search = "Alpha".into();
    let retained = client
        .read_visual_report(f.board, id, &VisualQuery::preview(retained_preview))
        .unwrap();
    assert_eq!(
        retained.saved_view, peer_saved,
        "peer metadata stays canonical while local draft dates are evaluated"
    );
    assert_eq!(retained.view_revision, peer_saved.revision);
    assert_eq!(retained.cards[0].start_date.as_deref(), Some("2026-12-10"));
    assert!(
        retained
            .saved_view
            .settings
            .as_ref()
            .unwrap()
            .search
            .is_empty()
    );
    assert_eq!(
        client.save_visual_view(f.board, &draft).unwrap(),
        peer_saved
    );
    db.execute("UPDATE personal_profiles SET time_zone='Invalid time zone',week_start='monday' WHERE account_id=$1",&[&owner]).unwrap();
    let fallback = client
        .read_visual_report(f.board, id, &VisualQuery::saved())
        .unwrap();
    assert_eq!(fallback.time_zone, "Australia/Brisbane");
    assert_eq!(fallback.week_start, UserWeekStart::Monday);
    let fallback_today: String = db
        .query_one(
            "SELECT to_char(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane','YYYY-MM-DD')",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(fallback.today, fallback_today);
    let fallback_columns = client.read_columns(f.board).unwrap();
    assert_eq!(
        fallback_columns.user_presentation.calendar_today(),
        Some(fallback.today.as_str())
    );
    assert_eq!(
        fallback_columns.user_presentation.calendar_week_start(),
        Some(UserWeekStart::Monday)
    );
    assert_eq!(
        fallback_columns.user_presentation.calendar_week_start(),
        Some(fallback.week_start)
    );
    let fallback_web_reply = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &web_headers,
        &columns_request,
    );
    assert_eq!(fallback_web_reply.status, 200);
    let (fallback_web, _) = boardcraft_client::gql::decode::<boardcraft_client::ColumnTable>(
        &columns_call,
        &json_body(&fallback_web_reply),
    )
    .unwrap();
    assert_eq!(
        fallback_web.checked().unwrap().user_presentation,
        fallback_columns.user_presentation
    );
    assert_eq!(
        fallback
            .cards
            .iter()
            .find(|card| card.id == FIRST)
            .unwrap()
            .start_date,
        Some("2026-11-30".into())
    );
    db.execute("UPDATE board_columns SET state=1 WHERE id=$1", &[&timeline])
        .unwrap();
    let unavailable = client
        .read_visual_report(f.board, id, &VisualQuery::saved())
        .unwrap();
    assert!(unavailable.cards.is_empty() && !unavailable.issues.is_empty());
    let canonical = client
        .read_view_catalog(f.board)
        .unwrap()
        .views
        .into_iter()
        .find(|view| view.id == id)
        .unwrap();
    assert_eq!(unavailable.saved_view, canonical);
    assert_eq!(
        (
            unavailable.saved_view.revision,
            unavailable.saved_view.settings.as_ref()
        ),
        (peer_saved.revision, peer_saved.settings.as_ref())
    );
    assert!(
        unavailable
            .saved_view
            .issues
            .iter()
            .any(|issue| issue.contains("Interval") && issue.contains("unavailable"))
    );
}

#[test]
fn kanban_views_keep_real_groups_and_recover_accepted_lane_creation() {
    let f = Fixture::with_titles(["Alpha", "Zulu"]);
    let owner = f.seed_account("kanban-owner", "password", Role::Owner);
    f.set_creator(owner);
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "kanban-owner", "password").unwrap();
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Kanban',0,true,false)",&[&workspace,&owner]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Kanban',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    let people = Uuid::new_v4();
    db.execute("INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Person','people',1)",&[&people,&f.board]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,'working')",&[&f.board,&status,&FIRST]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,people) VALUES($1,$2,$3,'people',1,$4)",&[&f.board,&people,&FIRST,&vec![owner.to_string()]]).unwrap();
    let id = Uuid::new_v4();
    let call = |document: &str, variables: Value| {
        let response = gql(
            host.port,
            Some(token.encoded()),
            json!({"query":document,"variables":variables}),
        );
        assert_eq!(response.status, 200, "{}", response.body);
        json_body(&response)
    };
    let save = "mutation($b:UUID!,$i:String!){saveVisualView(boardId:$b,input:$i){id kind revision settings{statusColumnId groupByColumnId}}}";
    let settings =
        json!({"status_column_id":status,"sorts":[{"column_id":"$name","direction":"desc"}]});
    let saved = call(
        save,
        json!({"b":f.board,"i":json!({"id":id,"name":"Workflow","expected_revision":0,"kind":"kanban","settings":settings}).to_string()}),
    );
    assert!(saved.get("errors").is_none(), "{saved}");
    assert_eq!(saved["data"]["saveVisualView"]["kind"], "kanban");
    assert_eq!(
        saved["data"]["saveVisualView"]["settings"]["groupByColumnId"],
        status.to_string()
    );
    let report = "query($b:UUID!,$v:UUID!,$i:String!){visualReport(boardId:$b,viewId:$v,input:$i){matchedItems issues peopleColumnId peopleColumnName lanes{id name total} cards{id name revision groupId statusLabelId people}}}";
    let accepted = call(report, json!({"b":f.board,"v":id,"i":"{}"}));
    assert!(accepted.get("errors").is_none(), "{accepted}");
    let accepted = &accepted["data"]["visualReport"];
    assert_eq!(accepted["matchedItems"], 2);
    assert_eq!(accepted["cards"][0]["name"], "Zulu");
    assert_eq!(accepted["cards"][1]["people"], json!([owner.to_string()]));
    assert_eq!(accepted["cards"][1]["groupId"], "main");
    assert_eq!(
        accepted["lanes"].as_array().unwrap().last().unwrap()["name"],
        "Blank"
    );
    assert!(
        accepted["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|lane| lane["total"] == 0)
    );
    let preview = call(
        report,
        json!({"b":f.board,"v":id,"i":json!({"settings":{"status_column_id":status,"group_by_column_id":status,"search":"Alpha","hidden_column_ids":[people.to_string()]}}).to_string()}),
    );
    assert!(preview.get("errors").is_none(), "{preview}");
    assert_eq!(preview["data"]["visualReport"]["matchedItems"], 1);
    assert!(preview["data"]["visualReport"]["peopleColumnId"].is_null());
    for sort in [json!({"column_id":status}), json!({"column_id":people})] {
        let sorted = call(
            report,
            json!({"b":f.board,"v":id,"i":json!({"settings":{"status_column_id":status,"group_by_column_id":status,"sorts":[sort]}}).to_string()}),
        );
        assert!(sorted.get("errors").is_none(), "{sorted}");
        assert_eq!(
            sorted["data"]["visualReport"]["cards"][0]["id"],
            FIRST.to_string()
        );
    }
    let create = "mutation($b:UUID!,$v:UUID!,$i:String!){createKanbanItem(boardId:$b,viewId:$v,input:$i){id title revision groupId}}";
    let new_id = Uuid::new_v4();
    let draft =
        json!({"id":new_id,"expected_view_revision":1,"name":"New card","status_label_id":"done"});
    let created = call(create, json!({"b":f.board,"v":id,"i":draft.to_string()}));
    assert!(created.get("errors").is_none(), "{created}");
    assert_eq!(created["data"]["createKanbanItem"]["groupId"], "main");
    assert_eq!(
        db.query_one(
            "SELECT value FROM item_cells WHERE item_id=$1 AND column_id=$2",
            &[&new_id, &status]
        )
        .unwrap()
        .get::<_, String>(0),
        "done"
    );
    db.execute(
        "UPDATE board_items SET title='Accepted later edit',revision=revision+1 WHERE id=$1",
        &[&new_id],
    )
    .unwrap();
    db.execute(
        "UPDATE item_cells SET value='working' WHERE item_id=$1 AND column_id=$2",
        &[&new_id, &status],
    )
    .unwrap();
    let retried = call(create, json!({"b":f.board,"v":id,"i":draft.to_string()}));
    assert!(retried.get("errors").is_none(), "{retried}");
    assert_eq!(
        retried["data"]["createKanbanItem"]["title"],
        "Accepted later edit"
    );
    assert_eq!(
        db.query_one(
            "SELECT value FROM item_cells WHERE item_id=$1 AND column_id=$2",
            &[&new_id, &status]
        )
        .unwrap()
        .get::<_, String>(0),
        "working"
    );
    let stale = call(
        create,
        json!({"b":f.board,"v":id,"i":json!({"id":Uuid::new_v4(),"expected_view_revision":2,"name":"Stale","status_label_id":null}).to_string()}),
    );
    assert!(stale.get("errors").is_some(), "{stale}");
    let invalid = call(
        save,
        json!({"b":f.board,"i":json!({"id":Uuid::new_v4(),"name":"Invalid","expected_revision":0,"kind":"kanban","settings":{"status_column_id":people}}).to_string()}),
    );
    assert!(invalid.get("errors").is_some(), "{invalid}");
    db.execute(
        "UPDATE status_labels SET state=1 WHERE column_id=$1 AND key='working'",
        &[&status],
    )
    .unwrap();
    {
        let mut tx = db.transaction().unwrap();
        let board = BoardId::new(f.board).unwrap();
        assert!(
            boardcraft_board::columns::set_status(
                &mut tx,
                board,
                status,
                ItemId::new(FIRST).unwrap(),
                1,
                Some("working".into())
            )
            .is_ok()
        );
        assert!(matches!(
            boardcraft_board::columns::set_status(
                &mut tx,
                board,
                status,
                ItemId::new(SECOND).unwrap(),
                1,
                Some("working".into())
            ),
            Err(boardcraft_board::columns::Error::Invalid)
        ));
        tx.commit().unwrap();
    }
    let archived_create = call(
        create,
        json!({"b":f.board,"v":id,"i":json!({"id":Uuid::new_v4(),"expected_view_revision":1,"name":"Inactive lane","status_label_id":"working"}).to_string()}),
    );
    assert!(archived_create.get("errors").is_some(), "{archived_create}");
    db.execute(
        "UPDATE status_labels SET state=0 WHERE column_id=$1 AND key='working'",
        &[&status],
    )
    .unwrap();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) SELECT gen_random_uuid(),$1,'main','Overflow card',generate_series(4,50004)",&[&f.board]).unwrap();
    let bounded = call(report, json!({"b":f.board,"v":id,"i":"{}"}));
    assert!(bounded.get("errors").is_none(), "{bounded}");
    assert_eq!(bounded["data"]["visualReport"]["matchedItems"], 50004);
    assert_eq!(bounded["data"]["visualReport"]["cards"], json!([]));
    assert_eq!(bounded["data"]["visualReport"]["lanes"], json!([]));
    assert!(
        bounded["data"]["visualReport"]["issues"][0]
            .as_str()
            .unwrap()
            .contains("50,000")
    );
    db.execute("DELETE FROM board_items WHERE id IN (SELECT id FROM board_items WHERE board_id=$1 AND title='Overflow card' ORDER BY id LIMIT 4)",&[&f.board]).unwrap();
    {
        let mut tx = db
            .build_transaction()
            .isolation_level(postgres::IsolationLevel::RepeatableRead)
            .start()
            .unwrap();
        let complete = boardcraft_board::views::visual_report(
            &mut tx,
            BoardId::new(f.board).unwrap(),
            owner,
            id,
            boardcraft_board::views::VisualQuery { settings: None },
            boardcraft_board::views::VisualContext {
                today: "2026-12-11".into(),
                time_zone: "Australia/Brisbane".into(),
                week_start: boardcraft_board::views::UserWeekStart::Monday,
            },
        )
        .unwrap();
        assert!(complete.issues.is_empty(), "{:?}", complete.issues);
        assert_eq!(complete.matched_items, 50_000);
        assert_eq!(complete.cards.len(), 50_000);
        assert_eq!(
            complete.lanes.iter().map(|lane| lane.total).sum::<usize>(),
            50_000
        );
    }
    db.execute("UPDATE board_columns SET state=1 WHERE id=$1", &[&status])
        .unwrap();
    let unavailable = call(report, json!({"b":f.board,"v":id,"i":"{}"}));
    assert!(unavailable.get("errors").is_none(), "{unavailable}");
    assert_eq!(unavailable["data"]["visualReport"]["cards"], json!([]));
    assert!(
        !unavailable["data"]["visualReport"]["issues"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn view_principal_avatars_keep_authorized_native_and_browser_projection() {
    use boardcraft_client::{EditClient, EditError, ViewPrincipal, gql};
    let f = Fixture::with_titles(["Venue A", "Venue B"]);
    let owner = f.seed_account("avatar-owner", "password", Role::Owner);
    let reader = f.seed_account("avatar-reader", "password", Role::Viewer);
    f.seed_account("avatar-outsider", "password", Role::Member);
    f.set_creator(owner);
    let workspace = Uuid::new_v4();
    let team = Uuid::new_v4();
    let avatar = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=";
    let mut db = f.connect();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Avatar workspace',0,true,false)", &[&workspace,&owner]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='Avatar board',position=0 WHERE board_id=$1", &[&f.board,&workspace]).unwrap();
    db.execute(
        "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2)",
        &[&workspace, &reader],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&f.board, &reader],
    )
    .unwrap();
    db.execute(
        "INSERT INTO personal_profiles(account_id,avatar_data_url) VALUES($1,$2)",
        &[&owner, &avatar],
    )
    .unwrap();
    db.execute(
        "INSERT INTO teams(id,name) VALUES($1,'Avatar team')",
        &[&team],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "avatar-reader", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let assert_principals = |principals: &[ViewPrincipal]| {
        assert!(
            principals
                .iter()
                .any(|principal| principal.id == owner.to_string()
                    && principal.avatar_data_url.as_deref() == Some(avatar))
        );
        assert!(
            principals
                .iter()
                .any(|principal| principal.id == reader.to_string()
                    && principal.avatar_data_url.is_none())
        );
        assert!(
            principals
                .iter()
                .any(|principal| principal.id == format!("team:{team}")
                    && principal.avatar_data_url.is_none())
        );
    };
    assert_principals(&client.read_view_principals(f.board, &[]).unwrap());
    let token = sign_in(&f.schema.config, "avatar-outsider", "password").unwrap();
    let outsider = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    assert_eq!(
        outsider.read_view_principals(f.board, &[]),
        Err(EditError::PermissionDenied)
    );

    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let call = gql::translate(
        "POST",
        &format!("/navigation/boards/{}/view-principals", f.board),
        Some(&json!({"retained_ids":[]})),
    )
    .unwrap();
    for (identity, allowed) in [("avatar-reader", true), ("avatar-outsider", false)] {
        let login = send(
            web.port,
            "POST",
            "/web/api/session",
            &[("Origin", &origin), ("Boardcraft-Web", "login")],
            &json!({"identifier":identity,"password":"password"}).to_string(),
        );
        assert_eq!(login.status, 200);
        let binding: String = serde_json::from_str(&login.body).unwrap();
        let cookie = login.cookie.unwrap();
        let cookie = cookie.split(';').next().unwrap();
        let reply = send(
            web.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", &origin),
                ("Cookie", cookie),
                ("Boardcraft-Web", &binding),
            ],
            &json!({"query":call.document,"variables":call.variables}).to_string(),
        );
        let decoded = gql::decode::<Vec<ViewPrincipal>>(&call, &json_body(&reply));
        if allowed {
            assert_principals(&decoded.unwrap().0);
        } else {
            assert_eq!(decoded, Err(EditError::PermissionDenied));
            assert!(!reply.body.contains(avatar));
        }
    }
}

#[test]
fn map_views_share_canonical_settings_isolate_previews_and_enforce_bounds() {
    use boardcraft_client::{
        EditClient, EditError, MapQuery, SaveMapView, ViewColumnWidth, ViewFacetsQuery, ViewFilter,
        ViewFilterGroup, ViewFilterMode, ViewFilterOperator, ViewPresentation, ViewRelativeDate,
        ViewSettings, ViewSort, ViewSortDirection, ViewStatusSort, ViewValidation,
    };
    let f = Fixture::with_titles(["Venue A", "Polar"]);
    let owner = f.seed_account("map-owner", "password", Role::Owner);
    f.set_creator(owner);
    let native_host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "map-owner", "password").unwrap();
    let client = EditClient::with_bearer(native_host.port, token.encoded()).unwrap();
    let column = Uuid::new_v4();
    let alternate = Uuid::new_v4();
    let amount = Uuid::new_v4();
    let segment = Uuid::new_v4();
    let assignee = Uuid::new_v4();
    let approved = Uuid::new_v4();
    let recorded = Uuid::new_v4();
    let created = Uuid::new_v4();
    let updated = Uuid::new_v4();
    let automatic = Uuid::new_v4();
    let team = Uuid::new_v4();
    let invalid = Uuid::new_v4();
    let child = Uuid::new_v4();
    let inactive = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Map CRM',0,true,false)", &[&workspace,&owner]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='CRM Map test',position=0 WHERE board_id=$1", &[&f.board,&workspace]).unwrap();
    for (id, title, kind, position) in [
        (column, "Venue map location", "location", 1_i64),
        (alternate, "Alternate location", "location", 2),
        (amount, "Amount", "number", 3),
        (segment, "Segment", "text", 4),
        (assignee, "Assignee", "people", 5),
        (approved, "Approved", "checkbox", 6),
        (recorded, "Recorded", "date", 7),
        (created, "Created", "creation_log", 8),
        (updated, "Updated", "last_updated", 9),
        (automatic, "Sequence", "auto_number", 10),
    ] {
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,$3,$4,$5)",
            &[&f.board, &id, &title, &kind, &position],
        )
        .unwrap();
    }
    let status: Uuid = db.query_one("SELECT id FROM board_columns WHERE board_id=$1 AND kind='status' AND state=0 ORDER BY position,id LIMIT 1", &[&f.board]).unwrap().get(0);
    let status_keys: Vec<String> = db.query("SELECT key FROM status_labels WHERE column_id=$1 AND key<>'empty' ORDER BY position LIMIT 2", &[&status]).unwrap().into_iter().map(|row| row.get(0)).collect();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'main','Broken',3)", &[&invalid,&f.board]).unwrap();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id) VALUES($1,$2,'main','Child',4,$3)", &[&child,&f.board,&FIRST]).unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'retired','Retired',1,false)", &[&f.board]).unwrap();
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'retired','Inactive group',0)", &[&inactive,&f.board]).unwrap();
    for (item, address, latitude, longitude) in [
        (FIRST, "Brisbane", "-27.470500", "153.026000"),
        (SECOND, "North Pole", "90.0000", "180.0000"),
        (invalid, "Broken coordinates", "NaN", "1"),
        (child, "Child address", "1", "1"),
        (inactive, "Inactive group", "1", "1"),
    ] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,location_address,location_latitude,location_longitude) VALUES($1,$2,$3,'location',1,$4,$5,$6)", &[&f.board,&column,&item,&address,&latitude,&longitude]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,location_address,location_latitude,location_longitude) VALUES($1,$2,$3,'location',1,'Alternate','-28','152')", &[&f.board,&alternate,&FIRST]).unwrap();
    for (item, number, text, status_key) in [
        (FIRST, 10_i32, "North", &status_keys[0]),
        (SECOND, 20, "South", &status_keys[1]),
        (invalid, 30, "", &status_keys[1]),
    ] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,number_value) VALUES($1,$2,$3,'number',1,$4::int)", &[&f.board,&amount,&item,&number]).unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,text_value) VALUES($1,$2,$3,'text',1,$4)", &[&f.board,&segment,&item,&text]).unwrap();
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value) VALUES($1,$2,$3,'status',1,$4) ON CONFLICT(column_id,item_id) DO UPDATE SET value=excluded.value", &[&f.board,&status,&item,&status_key]).unwrap();
    }
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,checked_value) VALUES($1,$2,$3,'checkbox',1,true),($1,$2,$4,'checkbox',1,false)", &[&f.board,&approved,&FIRST,&SECOND]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value) VALUES($1,$2,$3,'date',1,(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date),($1,$2,$4,'date',1,(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date-10)", &[&f.board,&recorded,&FIRST,&SECOND]).unwrap();
    db.execute(
        "INSERT INTO teams(id,name) VALUES($1,'Map inspectors')",
        &[&team],
    )
    .unwrap();
    db.execute(
        "INSERT INTO team_members(team_id,account_id) VALUES($1,$2)",
        &[&team, &owner],
    )
    .unwrap();
    for (item, principal) in [(FIRST, owner.to_string()), (SECOND, format!("team:{team}"))] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,people) VALUES($1,$2,$3,'people',1,$4)", &[&f.board,&assignee,&item,&vec![principal]]).unwrap();
    }
    db.execute("UPDATE board_items SET created_at=CASE WHEN id=$2 THEN '2099-02-03 15:30:45+00'::timestamptz ELSE '2099-02-03 02:00:00+00'::timestamptz END WHERE board_id=$1 AND id=ANY($3)", &[&f.board,&FIRST,&vec![FIRST,SECOND]]).unwrap();
    db.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,occurred_at,field,before_value,after_value) VALUES($1,$2,1,$3,'map-owner','2099-02-05 19:15:30+00','Name','Old venue','Venue A')", &[&f.board,&FIRST,&owner]).unwrap();

    let note = "Choose a Location column in Settings to configure this map.";
    let mut unconfigured_settings = ViewSettings::default();
    unconfigured_settings.configuration_note = Some(note.into());
    let id = Uuid::new_v4();
    let create = SaveMapView::new(id, "Venue Map".into(), 0, unconfigured_settings.clone());
    let unconfigured = client.save_map_view(f.board, &create).unwrap();
    assert!(unconfigured.shared);
    assert_eq!(unconfigured.revision, 1);
    assert_eq!(unconfigured.settings.as_ref(), Some(&unconfigured_settings));
    let no_location = SaveMapView::new(id, "Venue Map".into(), 1, ViewSettings::default());
    assert_eq!(
        client.save_map_view(f.board, &no_location),
        Err(EditError::ViewValidation(ViewValidation::Location))
    );
    let all = MapQuery::saved();
    let empty = client.read_map_report(f.board, id, &all).unwrap();
    assert!(empty.points.is_empty());
    assert!(
        empty
            .issues
            .iter()
            .any(|issue| issue.contains("Choose an available Location column"))
    );
    assert!(!empty.issues.iter().any(|issue| issue == note));
    let mut configured_settings = unconfigured_settings.clone();
    configured_settings.location_column_id = Some(column);
    let preview = client
        .read_map_report(f.board, id, &MapQuery::preview(configured_settings.clone()))
        .unwrap();
    assert_eq!((preview.matched_items, preview.points.len()), (3, 2));
    assert_eq!(
        preview
            .points
            .iter()
            .find(|point| point.id == FIRST)
            .unwrap()
            .latitude,
        "-27.470500"
    );
    assert_eq!(
        preview
            .points
            .iter()
            .find(|point| point.id == SECOND)
            .unwrap()
            .latitude,
        "90.0000"
    );
    // A saved Map's review note belongs to the view banner, independently of
    // the report's coordinate/filter issues, as in the application's Map definition.
    assert!(!preview.issues.iter().any(|issue| issue == note));
    let accepted = client
        .read_view_catalog(f.board)
        .unwrap()
        .views
        .into_iter()
        .find(|view| view.id == id)
        .unwrap();
    assert_eq!(
        (accepted.id, accepted.revision, accepted.settings.as_ref()),
        (
            unconfigured.id,
            unconfigured.revision,
            unconfigured.settings.as_ref()
        )
    );
    assert!(accepted.issues.iter().any(|issue| issue == note));
    let save = SaveMapView::new(id, "Venue Map".into(), 1, configured_settings.clone());
    let mut saved = client.save_map_view(f.board, &save).unwrap();
    assert_eq!(saved.revision, 2);
    configured_settings.configuration_note = None;
    let clear_preview = client
        .read_map_report(f.board, id, &MapQuery::preview(configured_settings.clone()))
        .unwrap();
    assert_eq!(clear_preview.points, preview.points);
    assert!(!clear_preview.issues.iter().any(|issue| issue == note));
    let accepted = client
        .read_view_catalog(f.board)
        .unwrap()
        .views
        .into_iter()
        .find(|view| view.id == id)
        .unwrap();
    assert_eq!(
        (accepted.id, accepted.revision, accepted.settings.as_ref()),
        (saved.id, saved.revision, saved.settings.as_ref())
    );
    let mut too_long = configured_settings.clone();
    too_long.configuration_note = Some("🗺".repeat(1001));
    assert_eq!(
        client.save_map_view(
            f.board,
            &SaveMapView::new(id, "Venue Map".into(), 2, too_long)
        ),
        Err(EditError::ViewValidation(ViewValidation::Limits))
    );
    saved = client
        .save_map_view(
            f.board,
            &SaveMapView::new(id, "Venue Map".into(), 2, configured_settings.clone()),
        )
        .unwrap();
    assert_eq!(saved.revision, 3);
    assert_eq!(saved.settings.as_ref(), Some(&configured_settings));
    assert_eq!(client.save_map_view(f.board, &create).unwrap(), saved);
    assert_eq!(
        client.save_map_view(f.board, &save),
        Err(EditError::Conflict)
    );
    assert_eq!(
        client.read_map_report(f.board, id, &all).unwrap().points,
        preview.points
    );
    let mut alternate_settings = configured_settings.clone();
    alternate_settings.location_column_id = Some(alternate);
    let alternate_preview = client
        .read_map_report(f.board, id, &MapQuery::preview(alternate_settings.clone()))
        .unwrap();
    assert_eq!(alternate_preview.points.len(), 1);
    assert_eq!(alternate_preview.points[0].address, "Alternate");
    assert_eq!(
        client
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .into_iter()
            .find(|view| view.id == id)
            .unwrap()
            .settings
            .as_ref(),
        Some(&configured_settings)
    );
    let mut searched_settings = configured_settings.clone();
    searched_settings.search = "Venue A".into();
    let one_venue = MapQuery::preview(searched_settings);
    let searched = client.read_map_report(f.board, id, &one_venue).unwrap();
    assert_eq!((searched.matched_items, searched.points.len()), (1, 1));

    let other_actor = f.seed_account("map-other", "password", Role::Member);
    let reader_actor = f.seed_account("map-reader", "password", Role::Viewer);
    for actor in [other_actor, reader_actor] {
        db.execute(
            "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2)",
            &[&workspace, &actor],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&f.board, &actor],
        )
        .unwrap();
    }
    let other_token = sign_in(&f.schema.config, "map-other", "password").unwrap();
    let other = EditClient::with_bearer(native_host.port, other_token.encoded()).unwrap();
    let reader_token = sign_in(&f.schema.config, "map-reader", "password").unwrap();
    let reader = EditClient::with_bearer(native_host.port, reader_token.encoded()).unwrap();
    for allowed in [&other, &reader] {
        assert_eq!(
            allowed
                .read_view_catalog(f.board)
                .unwrap()
                .views
                .into_iter()
                .find(|view| view.id == id)
                .unwrap(),
            saved
        );
        assert_eq!(
            allowed.read_map_report(f.board, id, &all).unwrap().points,
            preview.points
        );
    }
    assert_eq!(
        other
            .read_map_report(f.board, id, &MapQuery::preview(alternate_settings.clone()))
            .unwrap()
            .points,
        alternate_preview.points
    );
    assert_eq!(
        client.read_map_report(f.board, id, &all).unwrap().points,
        preview.points
    );
    assert_eq!(
        other
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .into_iter()
            .find(|view| view.id == id)
            .unwrap(),
        saved
    );
    let forbidden = SaveMapView::new(
        id,
        "Hijacked".into(),
        saved.revision,
        alternate_settings.clone(),
    );
    assert_eq!(
        other.save_map_view(f.board, &forbidden),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        reader.save_map_view(f.board, &forbidden),
        Err(EditError::PermissionDenied)
    );
    let member_view = SaveMapView::new(
        Uuid::new_v4(),
        "Member Map".into(),
        0,
        configured_settings.clone(),
    );
    let mut member_saved = other.save_map_view(f.board, &member_view).unwrap();
    assert_eq!(member_saved.owner, other_actor);
    let author_save = SaveMapView::new(
        member_saved.id,
        "Member Map".into(),
        member_saved.revision,
        alternate_settings.clone(),
    );
    member_saved = other.save_map_view(f.board, &author_save).unwrap();
    assert_eq!(member_saved.revision, 2);
    assert_eq!(
        other.save_map_view(f.board, &author_save),
        Err(EditError::Conflict)
    );
    member_saved = client
        .save_map_view(
            f.board,
            &SaveMapView::new(
                member_saved.id,
                "Reviewed Member Map".into(),
                member_saved.revision,
                configured_settings.clone(),
            ),
        )
        .unwrap();
    assert_eq!(
        (member_saved.owner, member_saved.revision),
        (other_actor, 3)
    );

    let condition = |column: String, operator, values: &[&str]| {
        let mut filter = ViewFilter::new(column, operator);
        filter.values = values.iter().map(|value| (*value).into()).collect();
        filter
    };
    for (filter, matched, plotted) in [
        (
            condition(
                segment.to_string(),
                ViewFilterOperator::Contains,
                &["north"],
            ),
            1,
            1,
        ),
        (
            condition(
                segment.to_string(),
                ViewFilterOperator::NotContains,
                &["north"],
            ),
            2,
            1,
        ),
        (
            condition(segment.to_string(), ViewFilterOperator::IsEmpty, &[]),
            1,
            0,
        ),
        (
            condition(segment.to_string(), ViewFilterOperator::IsNotEmpty, &[]),
            2,
            2,
        ),
        (
            condition(amount.to_string(), ViewFilterOperator::GreaterThan, &["15"]),
            2,
            1,
        ),
        (
            condition(amount.to_string(), ViewFilterOperator::Equals, &["10.00"]),
            1,
            1,
        ),
        (
            condition(approved.to_string(), ViewFilterOperator::Equals, &["true"]),
            1,
            1,
        ),
        (
            condition(approved.to_string(), ViewFilterOperator::Equals, &["false"]),
            1,
            1,
        ),
        (
            condition(recorded.to_string(), ViewFilterOperator::InLastDays, &["5"]),
            1,
            1,
        ),
    ] {
        let mut filtered_settings = configured_settings.clone();
        filtered_settings.filters.push(filter.clone());
        let report = reader
            .read_map_report(f.board, id, &MapQuery::preview(filtered_settings))
            .unwrap();
        assert_eq!(
            (report.matched_items, report.points.len()),
            (matched, plotted),
            "{filter:?}"
        );
    }
    for preset in [ViewRelativeDate::Today, ViewRelativeDate::ThisWeek] {
        let mut relative = ViewFilter::new(recorded.to_string(), ViewFilterOperator::Equals);
        relative.relative_date = Some(preset);
        let mut relative_settings = configured_settings.clone();
        relative_settings.filters.push(relative);
        let report = reader
            .read_map_report(f.board, id, &MapQuery::preview(relative_settings))
            .unwrap();
        assert_eq!((report.matched_items, report.points.len()), (1, 1));
        assert_eq!(report.points[0].id, FIRST);
    }
    for (audit_column, brisbane_date, timestamp_sql) in [
        (
            created,
            "2099-02-04",
            "SELECT created_at::text FROM board_items WHERE id=$1",
        ),
        (
            updated,
            "2099-02-06",
            "SELECT max(occurred_at)::text FROM item_activity WHERE item_id=$1 AND field<>''",
        ),
    ] {
        let mut audit_settings = configured_settings.clone();
        audit_settings.filters.push(condition(
            audit_column.to_string(),
            ViewFilterOperator::Equals,
            &[brisbane_date],
        ));
        let report = reader
            .read_map_report(f.board, id, &MapQuery::preview(audit_settings))
            .unwrap();
        assert_eq!(
            report
                .points
                .iter()
                .map(|point| point.id)
                .collect::<Vec<_>>(),
            vec![FIRST]
        );
        let expected_timestamp: String = db.query_one(timestamp_sql, &[&FIRST]).unwrap().get(0);
        let audit_facets = reader
            .read_view_facets(
                f.board,
                &ViewFacetsQuery::new(configured_settings.clone(), vec![audit_column.to_string()]),
            )
            .unwrap();
        assert!(
            audit_facets.columns[0]
                .values
                .iter()
                .any(|value| value.value == expected_timestamp && value.count == 1),
            "audit facets preserve the full timestamp rather than the filter's Brisbane date"
        );
    }
    let mut automatic_settings = configured_settings.clone();
    automatic_settings.filters.push(condition(
        automatic.to_string(),
        ViewFilterOperator::Equals,
        &["2"],
    ));
    let automatic_report = reader
        .read_map_report(f.board, id, &MapQuery::preview(automatic_settings))
        .unwrap();
    assert_eq!(
        automatic_report
            .points
            .iter()
            .map(|point| point.id)
            .collect::<Vec<_>>(),
        vec![SECOND]
    );
    let automatic_facets = reader
        .read_view_facets(
            f.board,
            &ViewFacetsQuery::new(configured_settings.clone(), vec![automatic.to_string()]),
        )
        .unwrap();
    for sequence in ["1", "2", "3"] {
        assert!(
            automatic_facets.columns[0]
                .values
                .iter()
                .any(|value| value.value == sequence && value.count == 1)
        );
    }
    let mut full = configured_settings.clone();
    full.filter_mode = ViewFilterMode::Any;
    full.filters = vec![
        condition(amount.to_string(), ViewFilterOperator::GreaterThan, &["5"]),
        condition(amount.to_string(), ViewFilterOperator::LessThan, &["0"]),
    ];
    let mut deepest = ViewFilterGroup::new(ViewFilterMode::Any);
    deepest.filters.push(condition(
        "$name".into(),
        ViewFilterOperator::Equals,
        &["Venue A"],
    ));
    let mut third = ViewFilterGroup::new(ViewFilterMode::All);
    third.filters.push(condition(
        status.to_string(),
        ViewFilterOperator::Equals,
        &[&status_keys[0]],
    ));
    third.groups.push(deepest);
    let mut second = ViewFilterGroup::new(ViewFilterMode::Any);
    second.filters.push(condition(
        "$name".into(),
        ViewFilterOperator::Equals,
        &["No match"],
    ));
    second.groups.push(third);
    let mut root = ViewFilterGroup::new(ViewFilterMode::All);
    root.filters.push(condition(
        segment.to_string(),
        ViewFilterOperator::Contains,
        &["north"],
    ));
    root.groups.push(second);
    full.filter_group = Some(root);
    let mut amount_sort = ViewSort::new(amount.to_string());
    amount_sort.direction = ViewSortDirection::Desc;
    let mut status_sort = ViewSort::new(status.to_string());
    status_sort.status_sort = ViewStatusSort::Alphabetical;
    full.sorts = vec![amount_sort, status_sort];
    full.group_ids = vec!["main".into()];
    full.hidden_column_ids = vec![column.to_string()];
    full.column_order = vec![amount.to_string(), column.to_string(), segment.to_string()];
    full.column_widths = vec![ViewColumnWidth::new(column.to_string(), 320)];
    full.collapsed_group_ids = vec!["main".into()];
    full.presentation = ViewPresentation::Flat;
    full.group_by_column_id = Some(status);
    full.show_empty_groups = true;
    full.group_by_status_sort = ViewStatusSort::Alphabetical;
    full.group_by_direction = ViewSortDirection::Desc;
    let detailed_id = Uuid::new_v4();
    let detailed = client
        .save_map_view(
            f.board,
            &SaveMapView::new(detailed_id, "Filtered offices".into(), 0, full.clone()),
        )
        .unwrap();
    assert_eq!(
        detailed.settings.as_ref(),
        Some(&full),
        "the typed GraphQL catalog retains every supported setting and all four group levels"
    );
    assert_eq!(
        client
            .read_view_catalog(f.board)
            .unwrap()
            .views
            .into_iter()
            .find(|view| view.id == detailed_id)
            .unwrap(),
        detailed
    );
    let filtered = reader
        .read_map_report(f.board, detailed_id, &MapQuery::saved())
        .unwrap();
    assert_eq!((filtered.matched_items, filtered.points.len()), (1, 1));
    assert_eq!(
        filtered.points[0].id, FIRST,
        "view-scoped column hiding leaves its active Location dependency eligible"
    );
    let mut ordered = full.clone();
    ordered.filters.clear();
    ordered.filter_group = None;
    assert_eq!(
        reader
            .read_map_report(f.board, id, &MapQuery::preview(ordered))
            .unwrap()
            .points,
        preview.points,
        "saved sort/group/column presentation settings do not reorder Map details"
    );
    let facets = reader
        .read_view_facets(
            f.board,
            &ViewFacetsQuery::new(
                full.clone(),
                vec![segment.to_string(), status.to_string(), "$group".into()],
            ),
        )
        .unwrap();
    assert_eq!(facets.matched_items, 1);
    assert!(
        facets
            .columns
            .iter()
            .find(|facet| facet.column_id == segment.to_string())
            .unwrap()
            .values
            .iter()
            .any(|value| value.value == "North" && value.count == 1)
    );
    let status_facet = facets
        .columns
        .iter()
        .find(|facet| facet.column_id == status.to_string())
        .unwrap();
    assert!(
        status_facet
            .values
            .iter()
            .any(|value| value.value == status_keys[0] && value.count == 1)
    );
    assert!(
        status_facet
            .values
            .iter()
            .any(|value| value.value == status_keys[1] && value.count == 0)
    );
    let mut me = configured_settings.clone();
    let mut me_filter = ViewFilter::new(assignee.to_string(), ViewFilterOperator::Contains);
    me_filter.current_user = true;
    me.filters.push(me_filter);
    let mine = client
        .read_map_report(f.board, id, &MapQuery::preview(me))
        .unwrap();
    assert_eq!(
        mine.points.len(),
        2,
        "Me includes direct and team assignments"
    );
    let unknown_principal = Uuid::new_v4().to_string();
    let principals = reader
        .read_view_principals(
            f.board,
            &[
                owner.to_string(),
                format!("team:{team}"),
                unknown_principal.clone(),
            ],
        )
        .unwrap();
    assert!(
        principals
            .iter()
            .any(|principal| principal.id == owner.to_string())
    );
    assert!(
        principals
            .iter()
            .any(|principal| principal.id == format!("team:{team}")
                && principal.name == "Map inspectors")
    );
    assert!(
        !principals
            .iter()
            .any(|principal| principal.id == unknown_principal)
    );

    let mut invalid_settings = configured_settings.clone();
    invalid_settings.filters.push(condition(
        amount.to_string(),
        ViewFilterOperator::Contains,
        &["1"],
    ));
    assert_eq!(
        client.read_map_report(f.board, id, &MapQuery::preview(invalid_settings)),
        Err(EditError::ViewValidation(ViewValidation::Operator))
    );
    let invalid_facets =
        ViewFacetsQuery::new(configured_settings.clone(), vec!["$name".into(); 13]);
    assert_eq!(
        reader.read_view_facets(f.board, &invalid_facets),
        Err(EditError::ViewValidation(ViewValidation::Facets))
    );
    let outsider_actor = f.seed_account("map-outsider", "password", Role::Member);
    assert_ne!(outsider_actor, owner);
    let outsider_token = sign_in(&f.schema.config, "map-outsider", "password").unwrap();
    let outsider = EditClient::with_bearer(native_host.port, outsider_token.encoded()).unwrap();
    assert_eq!(
        outsider.read_map_report(f.board, id, &all),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        outsider.read_view_facets(
            f.board,
            &ViewFacetsQuery::new(configured_settings.clone(), vec!["$group".into()])
        ),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        outsider.read_view_principals(f.board, &[format!("team:{team}")]),
        Err(EditError::PermissionDenied)
    );

    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"map-reader","password":"password"}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap();
    for call in [
        boardcraft_client::gql::translate(
            "POST",
            &format!("/navigation/boards/{}/views/{detailed_id}/map", f.board),
            Some(&serde_json::to_value(MapQuery::saved()).unwrap()),
        )
        .unwrap(),
        boardcraft_client::gql::translate(
            "POST",
            &format!("/navigation/boards/{}/view-facets", f.board),
            Some(
                &serde_json::to_value(ViewFacetsQuery::new(full.clone(), vec!["$group".into()]))
                    .unwrap(),
            ),
        )
        .unwrap(),
        boardcraft_client::gql::translate(
            "POST",
            &format!("/navigation/boards/{}/view-principals", f.board),
            Some(&json!({"retained_ids":[owner.to_string()]})),
        )
        .unwrap(),
    ] {
        let reply = send(
            web.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", &origin),
                ("Cookie", cookie),
                ("Boardcraft-Web", &binding),
            ],
            &json!({"query":call.document,"variables":call.variables}).to_string(),
        );
        let result = json_body(&reply);
        assert!(result.get("errors").is_none(), "{result}");
        assert!(
            !result["data"][call.field].is_string(),
            "settings query results are typed GraphQL objects"
        );
    }

    // The source permits three million UTF-16 value units. Control characters
    // occupy six JSON bytes each, then seven in GraphQL's JSON-string input.
    let escaped_value = "\u{1}".repeat(1000);
    assert_eq!(serde_json::to_string(&escaped_value).unwrap().len(), 6002);
    let mut maximal_filter = ViewFilter::new(segment.to_string(), ViewFilterOperator::Equals);
    maximal_filter.values = vec![escaped_value; 100];
    let mut maximal_settings = configured_settings.clone();
    maximal_settings.filters = vec![maximal_filter; 30];
    maximal_settings.search = "\u{1}".repeat(240);
    maximal_settings.configuration_note = Some("\u{1}".repeat(2000));
    let maximal_id = Uuid::new_v4();
    let maximal_draft = SaveMapView::new(
        maximal_id,
        "Maximum escaped settings".into(),
        0,
        maximal_settings.clone(),
    );
    let maximal_json = serde_json::to_string(&maximal_draft).unwrap();
    assert!(maximal_json.len() > 18_000_000);
    let maximal_call = boardcraft_client::gql::translate_text(
        "PUT",
        &format!("/navigation/boards/{}/map-views", f.board),
        Some(&maximal_json),
    )
    .unwrap();
    let maximal_envelope =
        json!({"query":maximal_call.document,"variables":maximal_call.variables}).to_string();
    assert!(maximal_envelope.len() > 21_000_000);
    assert!(maximal_envelope.len() < 32 * 1024 * 1024);
    let maximal_saved = client.save_map_view(f.board, &maximal_draft).unwrap();
    assert_eq!(maximal_saved.settings.as_ref(), Some(&maximal_settings));
    let canonical_maximal = client
        .read_view_catalog(f.board)
        .unwrap()
        .views
        .into_iter()
        .find(|view| view.id == maximal_id)
        .unwrap();
    assert!(
        canonical_maximal.id == maximal_saved.id
            && canonical_maximal.revision == maximal_saved.revision
            && canonical_maximal.settings == maximal_saved.settings,
        "The complete maximum-sized accepted definition must survive catalogue projection."
    );
    assert!(
        canonical_maximal
            .issues
            .iter()
            .any(|issue| Some(issue) == maximal_settings.configuration_note.as_ref())
    );

    let maximal_report = client
        .read_map_report(
            f.board,
            maximal_id,
            &MapQuery::preview(maximal_settings.clone()),
        )
        .unwrap();
    assert_eq!(maximal_report.matched_items, 0);
    assert!(maximal_report.points.is_empty());
    assert_eq!(
        client
            .read_view_facets(
                f.board,
                &ViewFacetsQuery::new(maximal_settings, vec!["$name".into()])
            )
            .unwrap()
            .matched_items,
        0
    );

    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) SELECT gen_random_uuid(),$1,'main','Bulk '||n,n+10 FROM generate_series(1,9000)n", &[&f.board]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,location_address,location_latitude,location_longitude) SELECT $1,$2,id,'location',1,repeat('x',1300),'-27','153' FROM board_items WHERE board_id=$1 AND title LIKE 'Bulk %'", &[&f.board,&column]).unwrap();
    let large = client.read_map_report(f.board, id, &all).unwrap();
    assert_eq!(large.points.len(), 9002);
    assert!(large.points.iter().any(|point| point.address.len() == 1300));
    let whole_facets = reader
        .read_view_facets(
            f.board,
            &ViewFacetsQuery::new(
                configured_settings.clone(),
                vec!["$group".into(), "$name".into()],
            ),
        )
        .unwrap();
    assert_eq!(whole_facets.matched_items, 9003);
    assert!(
        whole_facets
            .columns
            .iter()
            .find(|facet| facet.column_id == "$group")
            .unwrap()
            .values
            .iter()
            .any(|value| value.value == "main" && value.count == 9003)
    );
    let names = whole_facets
        .columns
        .iter()
        .find(|facet| facet.column_id == "$name")
        .unwrap();
    assert!(names.has_more);
    assert_eq!(names.values.len(), 100);
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) SELECT gen_random_uuid(),$1,'main','Overflow '||n,n+10000 FROM generate_series(1,1001)n", &[&f.board]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,location_address,location_latitude,location_longitude) SELECT $1,$2,id,'location',1,'Stored location','-27','153' FROM board_items WHERE board_id=$1 AND title LIKE 'Overflow %'", &[&f.board,&column]).unwrap();
    let overflow = client.read_map_report(f.board, id, &all).unwrap();
    assert!(overflow.points.is_empty());
    assert!(
        overflow
            .issues
            .iter()
            .any(|issue| issue.contains("more than 10,000"))
    );
    assert_eq!(
        client
            .read_map_report(f.board, id, &one_venue)
            .unwrap()
            .points,
        searched.points
    );

    for state in [1_i16, 2] {
        db.execute(
            "UPDATE board_columns SET state=$2 WHERE id=$1",
            &[&column, &state],
        )
        .unwrap();
        let unavailable = client.read_map_report(f.board, id, &one_venue).unwrap();
        assert_eq!(unavailable.matched_items, 0);
        assert!(unavailable.points.is_empty());
        assert!(
            unavailable
                .issues
                .iter()
                .any(|issue| issue.contains("Venue map location") && issue.contains("unavailable"))
        );
        assert_eq!(
            client
                .read_view_catalog(f.board)
                .unwrap()
                .views
                .into_iter()
                .find(|view| view.id == id)
                .unwrap()
                .settings
                .as_ref()
                .unwrap()
                .location_column_id,
            Some(column)
        );
        if state == 2 {
            let retained = SaveMapView::new(
                id,
                "Venue Map".into(),
                saved.revision,
                configured_settings.clone(),
            );
            let accepted = client.save_map_view(f.board, &retained).unwrap();
            assert_eq!(accepted.settings.as_ref(), Some(&configured_settings));
            assert_eq!(accepted.revision, saved.revision + 1);
            assert_eq!(
                client.save_map_view(f.board, &retained),
                Err(EditError::Conflict)
            );
            assert!(
                client
                    .read_map_report(f.board, id, &one_venue)
                    .unwrap()
                    .points
                    .is_empty()
            );
        }
        db.execute("UPDATE board_columns SET state=0 WHERE id=$1", &[&column])
            .unwrap();
        assert_eq!(
            client
                .read_map_report(f.board, id, &one_venue)
                .unwrap()
                .points,
            searched.points
        );
    }
}

#[test]
fn selection_tools_preserve_rows_and_destination_values() {
    use boardcraft_client::{ColumnMapping, EditClient, EditError, SelectionAction, TableCommand};

    let f = Fixture::with_titles(["=Parent", "Existing parent"]);
    let actor = f.seed_account("selection-owner", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let destination = Uuid::new_v4();
    let existing = Uuid::new_v4();
    let child = Uuid::new_v4();
    let hidden = Uuid::new_v4();
    let mut db = f.connect();
    let mut board = Board::new(BoardId::new(destination).unwrap());
    board
        .add_item(ItemId::new(existing).unwrap(), "Destination item")
        .unwrap();
    store::create_board(&mut db, &board).unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         VALUES ($1,$2,'Selection',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position)
         VALUES ($1,$3,$4,'Source',0),($2,$3,$4,'Destination',1)",
        &[&f.board, &destination, &actor, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,title,position,parent_item_id)
         VALUES ($1,$2,'Child',3,$3)",
        &[&child, &f.board, &FIRST],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position,state)
         VALUES ($1,$2,'Retained text','text',1,2)",
        &[&hidden, &f.board],
    )
    .unwrap();
    let status = |db: &mut postgres::Client, board: Uuid| -> Uuid {
        db.query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&board],
        )
        .unwrap()
        .get(0)
    };
    let source_status = status(&mut db, f.board);
    let target_status = status(&mut db, destination);
    db.execute(
        "UPDATE status_labels SET label='Keep working' WHERE column_id=$1 AND key='working'",
        &[&target_status],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision)
         VALUES ($1,$2,$3,'status','working',1),($4,$5,$6,'status','working',1)",
        &[
            &f.board,
            &source_status,
            &FIRST,
            &destination,
            &target_status,
            &existing,
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision)
         VALUES ($1,$2,$3,'text','A retained value',1)",
        &[&f.board, &hidden, &child],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "selection-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let csv = client.export_selection(f.board, &[FIRST]).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.starts_with("\u{feff}\"Item ID\",\"Parent item ID\",\"Name\",\"Group\",\"State\",\"Status\",\"Retained text\""));
    assert!(csv.contains("\"'=Parent\""));
    assert!(csv.contains("\"A retained value\""));

    let change = |items, action| TableCommand::Selection {
        operation: Uuid::new_v4(),
        board_revision: client
            .read_main_table_structure(f.board)
            .unwrap()
            .revision(),
        items,
        action,
    };
    let duplicate = change(vec![(FIRST, 1), (child, 1)], SelectionAction::Duplicate);
    client.submit_table(f.board, duplicate.clone()).unwrap();
    client.submit_table(f.board, duplicate).unwrap();
    let copy: Uuid = db
        .query_one(
            "SELECT id FROM board_items WHERE board_id=$1 AND title='=Parent' AND id<>$2",
            &[&f.board, &FIRST],
        )
        .unwrap()
        .get(0);
    let copy_child: Uuid = db
        .query_one(
            "SELECT id FROM board_items WHERE board_id=$1 AND parent_item_id=$2 AND title='Child'",
            &[&f.board, &copy],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        db.query_one(
            "SELECT text_value FROM item_cells WHERE item_id=$1 AND column_id=$2",
            &[&copy_child, &hidden]
        )
        .unwrap()
        .get::<_, String>(0),
        "A retained value"
    );
    assert_eq!(
        client.submit_table(
            f.board,
            change(vec![(copy, 1)], SelectionAction::ConvertToSubitem(SECOND))
        ),
        Err(EditError::SelectionNested)
    );
    client
        .submit_table(
            f.board,
            change(
                vec![(copy_child, 1)],
                SelectionAction::ConvertToItem("main".into()),
            ),
        )
        .unwrap();
    client
        .submit_table(
            f.board,
            change(
                vec![(copy_child, 2)],
                SelectionAction::ConvertToSubitem(copy),
            ),
        )
        .unwrap();
    let transfer = change(
        vec![(copy, 1)],
        SelectionAction::MoveToBoard {
            board: destination,
            group: "main".into(),
            mappings: vec![
                ColumnMapping {
                    source_column_id: source_status,
                    target_column_id: Some(target_status),
                },
                ColumnMapping {
                    source_column_id: hidden,
                    target_column_id: None,
                },
            ],
        },
    );
    client.submit_table(f.board, transfer.clone()).unwrap();
    client.submit_table(f.board, transfer).unwrap();
    let row = db
        .query_one(
            "SELECT board_id,parent_item_id FROM board_items WHERE id=$1",
            &[&copy_child],
        )
        .unwrap();
    assert_eq!(
        (row.get::<_, Uuid>(0), row.get::<_, Uuid>(1)),
        (destination, copy)
    );
    let values = db
        .query(
            "SELECT v.item_id,s.label FROM item_cells v JOIN status_labels s
         ON (s.column_id,s.key)=(v.column_id,v.value) WHERE v.column_id=$1",
            &[&target_status],
        )
        .unwrap()
        .into_iter()
        .map(|row| (row.get::<_, Uuid>(0), row.get::<_, String>(1)))
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(values[&existing], "Keep working");
    assert_eq!(values[&copy], "Working on it");
    assert_eq!(
        db.query_one(
            "SELECT c.state,v.text_value FROM item_cells v JOIN board_columns c ON c.id=v.column_id
             WHERE v.board_id=$1 AND v.item_id=$2 AND c.title='Retained text'",
            &[&destination, &copy_child],
        )
        .unwrap()
        .get::<_, String>(1),
        "A retained value",
    );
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
            "query": "query BoardRead($id: UUID!) { apiVersion board(boardId: $id) { board { id name revision } items { id name revision } } } query ApiOnly { apiVersion }",
            "variables": {"id": f.board},
            "operationName": "BoardRead"
        }),
    );
    assert_eq!(body.status, 200);
    let body = json_body(&body);
    assert!(
        body["errors"].is_null(),
        "unexpected GraphQL errors: {body}"
    );
    assert_eq!(body["data"]["apiVersion"], "boardcraft-graphql-1");
    let snapshot = payload(&body, "board");
    assert_eq!(snapshot["board"]["id"], f.board.to_string());
    assert_eq!(snapshot["items"][0]["id"], FIRST.to_string());
    assert_eq!(snapshot["items"][0]["name"], "Review");
}

#[test]
fn main_table_structure_preserves_counts_without_item_or_cell_values() {
    let f = Fixture::with_titles(["Review", "Draft"]);
    let login = Uuid::new_v4().to_string();
    let password = Uuid::new_v4().to_string();
    let actor = f.seed_account(&login, &password, Role::Member);
    f.set_creator(actor);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Visible',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES ($1,'empty','Empty',1,true)",
        &[&f.board],
    )
    .unwrap();
    let amount = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Amount','number',1)",
        &[&amount, &f.board],
    )
    .unwrap();
    for (item, value) in [(FIRST, "5"), (SECOND, "7")] {
        db.execute(
            "INSERT INTO item_cells(board_id,column_id,item_id,kind,number_value,revision)
             VALUES($1,$2,$3,'number',$4::text::numeric,1)",
            &[&f.board, &amount, &item, &value],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id)
         VALUES($1,$2,'main','Child',10,$3)",
        &[&Uuid::new_v4(), &f.board, &FIRST],
    )
    .unwrap();
    drop(db);
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, &login, &password).unwrap();
    let client = boardcraft_client::EditClient::with_bearer(host.port, token.encoded()).unwrap();

    let scoped = gql(
        f.host.port,
        Some(token.encoded()),
        json!({
            "query": "query($id: UUID!) { board(boardId: $id, includeColumnSummaries: true) { groups { summaries { columnId } } } }",
            "variables": {"id": f.board}
        }),
    );
    assert_eq!(scoped.status, 200);
    let scoped = json_body(&scoped);
    assert!(scoped["errors"].is_null(), "{scoped}");
    assert_eq!(
        scoped["data"]["board"]["groups"][0]["summaries"],
        Value::Null
    );

    let requested_items = gql(
        host.port,
        Some(token.encoded()),
        json!({
            "query": "query($id: UUID!) { board(boardId: $id, includeItems: false) { items { id } groups { summaries { columnId } } } }",
            "variables": {"id": f.board}
        }),
    );
    assert_eq!(requested_items.status, 200);
    assert_eq!(
        payload(&json_body(&requested_items), "board")["items"],
        json!([])
    );
    assert_eq!(
        payload(&json_body(&requested_items), "board")["groups"][0]["summaries"],
        Value::Null
    );

    let structure = client.read_main_table_structure(f.board).unwrap();
    let accepted = client.read_main_table(f.board).unwrap();
    assert_eq!(structure.revision(), accepted.revision());
    assert_eq!(structure.view_revision(), accepted.view_revision());
    assert_eq!(structure.groups().len(), 2);
    assert_eq!(structure.groups()[0].item_count(), 3);
    assert_eq!(structure.groups()[1].item_count(), 0);
    assert_eq!(structure.groups()[0].subitem_count_for(FIRST), 1);
    assert_eq!(structure.groups()[0].subitem_count_for(SECOND), 0);
    for (group, full) in structure.groups().iter().zip(accepted.groups()) {
        assert_eq!(group.id(), full.id());
        assert_eq!(group.colour(), full.colour());
        assert_eq!(group.item_count(), full.items().len());
        assert!(group.items().is_empty());
        assert!(full.summaries().is_none());
    }
    let total = |read: &boardcraft_client::MainTableRead| {
        read.groups()[0]
            .summaries()
            .unwrap()
            .iter()
            .find(|entry| entry.column_id == amount)
            .and_then(|entry| entry.value.clone())
            .unwrap()
    };
    assert_eq!(total(&structure), "12");
    assert_eq!(structure.groups()[1].summaries().unwrap(), []);
    let filtered = client
        .read_main_table_structure_with_search(f.board, "Review")
        .unwrap();
    assert!(filtered.search_revision().is_some());
    // The matching root keeps the child the application reads with it; only the
    // root gates the search and the footer summary.
    assert_eq!(filtered.groups()[0].item_count(), 2);
    assert_eq!(filtered.groups()[0].subitem_count(), 1);
    assert_eq!(total(&filtered), "5");

    // Software Development retains the imported Name width when the toolbar
    // submits a preview. Unknown column ids must still fail validation.
    let preview = |column: &str| {
        let settings = json!({
            "search":"Review",
            "column_widths":[{"column_id":column,"width":698}]
        });
        json_body(&gql(
            host.port,
            Some(token.encoded()),
            json!({
                "query":"query($board:UUID!,$settings:String!){board(boardId:$board,includeItems:false,viewSettings:$settings){groups{id itemCount}}}",
                "variables":{"board":f.board,"settings":settings.to_string()}
            }),
        ))
    };
    let imported = preview("name");
    assert_eq!(payload(&imported, "board")["groups"][0]["itemCount"], 2);
    assert_eq!(preview("missing")["errors"][0]["message"], "view_column");

    let mut loaded = structure.clone();
    loaded.replace_loaded_items(
        structure.groups()[0].id(),
        accepted.groups()[0].items().to_vec(),
    );
    assert!(!loaded.replace_summaries(&filtered));
    assert!(loaded.replace_summaries(&structure));
    assert_eq!(loaded.groups()[0].items(), accepted.groups()[0].items());
    assert_eq!(total(&loaded), "12");

    let structure = client.read_column_structure(f.board).unwrap();
    let accepted = client.read_columns(f.board).unwrap();
    assert_eq!(structure.columns, accepted.columns);
    assert!(structure.cells.is_empty());
    assert!(!accepted.cells.is_empty());
}

#[test]
fn main_table_window_returns_only_requested_active_rows_in_physical_order() {
    let f = Fixture::with_titles(["First", "Second"]);
    let login = Uuid::new_v4().to_string();
    let password = Uuid::new_v4().to_string();
    let actor = f.seed_account(&login, &password, Role::Member);
    f.set_creator(actor);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Visible',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active)
         VALUES ($1,'empty','Empty',1,true),($1,'later','Later',2,true)",
        &[&f.board],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET group_id='later' WHERE (board_id,id)=($1,$2)",
        &[&f.board, &FIRST],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, &login, &password).unwrap();
    let client = boardcraft_client::EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let structure = client.read_main_table_structure(f.board).unwrap();
    let full = client.read_columns(f.board).unwrap();
    assert!(structure.is_structure());
    assert_eq!(structure.groups()[1].item_count(), 0);

    for (offset, expected) in [SECOND, FIRST].into_iter().enumerate() {
        let window = client.read_main_table_window(f.board, offset, 1).unwrap();
        assert_eq!(window.board_revision, structure.revision());
        assert_eq!(window.view_revision, structure.view_revision());
        assert_eq!(window.items.len(), 1);
        assert_eq!(window.items[0].id, expected);
        assert_eq!(window.columns.columns, full.columns);
        assert!(!window.columns.cells.is_empty());
        assert!(
            window
                .columns
                .cells
                .iter()
                .all(|cell| cell.item_id == expected)
        );
        let status = window.status.unwrap();
        assert_eq!(status.cells.len(), 1);
        assert_eq!(status.cells[0].item_id, expected);
    }

    let tail = client.read_main_table_window(f.board, 2, 40).unwrap();
    assert!(tail.items.is_empty());
    assert!(tail.columns.cells.is_empty());
    assert!(tail.status.unwrap().cells.is_empty());
    assert!(client.read_main_table_window(f.board, 0, 129).is_err());

    // A name edit can advance an item while leaving the board revision
    // alone. Warm pages must discard the accepted membership identity then.
    let query = boardcraft_client::TableViewQuery::saved(None);
    let before = client.read_table_structure(f.board, &query).unwrap();
    let renamed = client
        .rename(
            f.board,
            SECOND,
            &boardcraft_client::NameEdit {
                title: "Second renamed".into(),
                revision: 1,
            },
        )
        .unwrap();
    let fresh = client.read_table_window(f.board, &query, 0, 1).unwrap();
    assert_eq!(fresh.board_revision, structure.revision());
    assert_eq!(fresh.items[0].title, renamed.title);
    assert_eq!(fresh.items[0].revision, renamed.revision);
    assert_ne!(fresh.search_revision, before.search_revision());
    let rebuilt = client.read_table_structure(f.board, &query).unwrap();
    assert_eq!(fresh.search_revision, rebuilt.search_revision());
    let seek = client
        .read_projected_table_view_item(f.board, &query, FIRST)
        .unwrap();
    assert_eq!(seek.offset, 1);
    assert_eq!(seek.items[0].id, FIRST);
    assert_eq!(seek.search_revision, fresh.search_revision);
    assert!(
        client
            .read_projected_table_view_item(f.board, &query, Uuid::new_v4())
            .unwrap()
            .items
            .is_empty()
    );
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,position,title)
         SELECT gen_random_uuid(),$1,'later',n+100,'Additional '||n
         FROM generate_series(1,500) n",
        &[&f.board],
    )
    .unwrap();
    let structure = client.read_main_table_structure(f.board).unwrap();
    assert!(structure.is_structure());
    assert_eq!(structure.groups()[2].item_count(), 501);
    assert!(
        structure
            .groups()
            .iter()
            .all(|group| group.items().is_empty())
    );
    let last = client.read_main_table_window(f.board, 501, 1).unwrap();
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.items[0].title, "Additional 500");
}

#[test]
fn deep_table_pages_and_item_seeks_follow_one_fresh_native_and_browser_order() {
    use boardcraft_client::{
        EditClient, EditError, ItemReorder, NameEdit, TableViewQuery, TableWindow, gql,
    };
    let f = Fixture::with_titles(["First", "Second"]);
    let actor = f.seed_account("deep-pages-owner", "password", Role::Owner);
    f.set_creator(actor);
    let mut db = f.connect();
    let migration = db.query_one(
        "SELECT EXISTS(SELECT 1 FROM boardcraft_migrations WHERE version=84), to_regclass('board_items_active_parent_order') IS NOT NULL",
        &[],
    ).unwrap();
    assert!(migration.get::<_, bool>(0));
    assert!(migration.get::<_, bool>(1));
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Deep pages',0,true,false)", &[&workspace, &actor]).unwrap();
    db.execute("UPDATE board_policies SET workspace_id=$2,name='Deep pages',position=0,kind='main' WHERE board_id=$1", &[&f.board, &workspace]).unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'deep','Deep',1,true)", &[&f.board]).unwrap();
    let roots: Vec<_> = (0..4096).map(|n| Uuid::from_u128(10_000 + n)).collect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,position,title) SELECT id,$1,'deep',ordinality-1,'Root '||(ordinality-1) FROM unnest($2::uuid[]) WITH ORDINALITY seeded(id,ordinality)",
        &[&f.board, &roots],
    ).unwrap();
    let parents: Vec<_> = roots.iter().skip(511).step_by(512).copied().collect();
    let children: Vec<_> = (0..parents.len())
        .map(|n| Uuid::from_u128(20_000 + n as u128))
        .collect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,position,title,parent_item_id) SELECT id,$1,'deep',0,'Child '||ordinality,parent FROM unnest($2::uuid[],$3::uuid[]) WITH ORDINALITY seeded(id,parent,ordinality)",
        &[&f.board, &children, &parents],
    ).unwrap();
    let mut expected = vec![FIRST, SECOND];
    for (index, root) in roots.iter().enumerate() {
        expected.push(*root);
        if index % 512 == 511 {
            expected.push(children[index / 512]);
        }
    }
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "deep-pages-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let query = TableViewQuery::saved(None);
    let structure = client.read_table_structure(f.board, &query).unwrap();
    assert_eq!(
        structure
            .groups()
            .iter()
            .map(|group| group.item_count())
            .sum::<usize>(),
        expected.len()
    );
    let origin = format!("http://127.0.0.1:{}", host.port);
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        r#"{"identifier":"deep-pages-owner","password":"password"}"#,
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let browser = |offset: usize, limit: usize| {
        let call = gql::translate(
            "POST",
            &format!(
                "/navigation/boards/{}/main-table/window/{offset}/{limit}",
                f.board
            ),
            Some(&serde_json::to_value(&query).unwrap()),
        )
        .unwrap();
        let reply = send(
            host.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", &origin),
                ("Boardcraft-Web", &binding),
                ("Cookie", cookie),
            ],
            &json!({"query":call.document,"variables":call.variables}).to_string(),
        );
        assert_eq!(reply.status, 200);
        gql::decode::<TableWindow>(&call, &json_body(&reply))
            .unwrap()
            .0
            .checked_view(offset, limit)
            .unwrap()
    };
    let fingerprint = structure.search_revision();
    for offset in [
        0,
        48,
        2048,
        4032,
        4080,
        expected.len() - 2,
        expected.len(),
        100_000,
    ] {
        let end = (offset + 48).min(expected.len());
        let wanted = expected.get(offset..end).unwrap_or_default();
        for page in [
            client
                .read_table_window(f.board, &query, offset, 48)
                .unwrap(),
            browser(offset, 48),
        ] {
            assert_eq!(page.offset, offset);
            assert_eq!(page.search_revision, fingerprint);
            assert_eq!(
                page.items.iter().map(|item| item.id).collect::<Vec<_>>(),
                wanted
            );
        }
    }
    assert!(
        client
            .read_table_window(f.board, &query, 100_001, 48)
            .is_err()
    );
    let late = *roots.last().unwrap();
    let child = *children.last().unwrap();
    for (id, ordinal) in [(late, expected.len() - 2), (child, expected.len() - 1)] {
        let seek = client
            .read_projected_table_view_item(f.board, &query, id)
            .unwrap();
        assert_eq!(seek.offset, ordinal);
        assert_eq!(seek.items[0].id, id);
        assert_eq!(seek.search_revision, fingerprint);
    }
    let missing = client
        .read_projected_table_view_item(f.board, &query, Uuid::new_v4())
        .unwrap();
    assert_eq!(missing.offset, 0);
    assert!(missing.items.is_empty());
    let store_query = serde_json::from_value(serde_json::to_value(&query).unwrap()).unwrap();
    let mut tx = db.transaction().unwrap();
    let direct = boardcraft_board::views::table_window(
        &mut tx,
        BoardId::new(f.board).unwrap(),
        actor,
        &store_query,
        4032,
        48,
        None,
    )
    .unwrap();
    assert_eq!(
        direct.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        expected[4032..4080]
    );
    assert_eq!(Some(direct.search_revision), fingerprint);
    let direct_seek = boardcraft_board::views::table_window(
        &mut tx,
        BoardId::new(f.board).unwrap(),
        actor,
        &store_query,
        0,
        1,
        Some(child),
    )
    .unwrap();
    assert_eq!(direct_seek.offset as usize, expected.len() - 1);
    assert_eq!(direct_seek.items[0].id, child);
    assert_eq!(Some(direct_seek.search_revision), fingerprint);
    tx.commit().unwrap();
    let renamed = client
        .rename(
            f.board,
            late,
            &NameEdit {
                title: "Renamed late parent".into(),
                revision: 1,
            },
        )
        .unwrap();
    let fresh = client
        .read_projected_table_view_item(f.board, &query, late)
        .unwrap();
    assert_eq!(fresh.offset, expected.len() - 2);
    assert_eq!(fresh.items[0].title, renamed.title);
    assert_eq!(fresh.items[0].revision, renamed.revision);
    assert_ne!(fresh.search_revision, fingerprint);
    client
        .reorder_main_table_item(
            f.board,
            late,
            &ItemReorder::new(
                Uuid::new_v4(),
                "deep",
                roots[0],
                false,
                fresh.board_revision,
                renamed.revision,
            ),
        )
        .unwrap();
    expected.truncate(expected.len() - 2);
    expected.splice(2..2, [late, child]);
    let moved = client
        .read_projected_table_view_item(f.board, &query, late)
        .unwrap();
    assert_eq!(moved.offset, 2);
    assert_ne!(moved.search_revision, fresh.search_revision);
    let child_seek = client
        .read_projected_table_view_item(f.board, &query, child)
        .unwrap();
    assert_eq!(child_seek.offset, 3);
    assert_eq!(child_seek.search_revision, moved.search_revision);
    let mut tx = db.transaction().unwrap();
    let direct_seek = boardcraft_board::views::table_window(
        &mut tx,
        BoardId::new(f.board).unwrap(),
        actor,
        &store_query,
        0,
        1,
        Some(child),
    )
    .unwrap();
    assert_eq!(direct_seek.offset, 3);
    assert_eq!(Some(direct_seek.search_revision), moved.search_revision);
    tx.commit().unwrap();
    for offset in [0, 4032, 4080] {
        let end = (offset + 48).min(expected.len());
        for page in [
            client
                .read_table_window(f.board, &query, offset, 48)
                .unwrap(),
            browser(offset, 48),
        ] {
            assert_eq!(
                page.items.iter().map(|item| item.id).collect::<Vec<_>>(),
                expected[offset..end]
            );
            assert_eq!(page.search_revision, moved.search_revision);
        }
    }
    // An accepted ID snapshot never replaces per-request session authorization.
    revoke(&f.schema.config, &token).unwrap();
    assert_eq!(
        client.read_table_window(f.board, &query, 4032, 48).err(),
        Some(EditError::SessionRejected)
    );
    assert_eq!(browser(4032, 48).items[0].id, expected[4032]);
}

#[test]
fn running_timer_filter_does_not_reuse_a_frozen_projection() {
    use boardcraft_board::views::{
        TableReadCache, TableViewQuery, ViewFilter, ViewFilterOperator, ViewSettings,
    };
    let f = Fixture::with_titles(["Running", "No timer"]);
    let actor = f.seed_account("timer-reader", "password", Role::Owner);
    f.set_creator(actor);
    let board = BoardId::new(f.board).unwrap();
    let mut db = f.connect();
    let column = Uuid::new_v4();
    db.execute("INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Timer','time_tracking',1)", &[&column,&f.board]).unwrap();
    // First initialize the accepted definitions, outside the timed observation.
    let mut tx = db.transaction().unwrap();
    boardcraft_board::views::read_catalog(&mut tx, board, actor).unwrap();
    tx.commit().unwrap();
    let mut filter = ViewFilter::new(column.to_string(), ViewFilterOperator::GreaterThan);
    filter.values = vec!["3".into()];
    let mut settings = ViewSettings::default();
    settings.filters.push(filter);
    let query = TableViewQuery {
        view_id: None,
        settings: Some(settings),
    };
    let mut cache = TableReadCache::default();
    db.execute("INSERT INTO time_tracking_sessions(id,board_id,item_id,column_id,actor_id,started_at) VALUES($1,$2,$3,$4,$5,CURRENT_TIMESTAMP)", &[&Uuid::new_v4(),&f.board,&FIRST,&column,&actor]).unwrap();
    let read = |db: &mut postgres::Client, cache: &mut TableReadCache| {
        let mut tx = db
            .build_transaction()
            .isolation_level(postgres::IsolationLevel::RepeatableRead)
            .start()
            .unwrap();
        let prepared = cache.read(&mut tx, board, actor, &query).unwrap();
        let page = prepared.window(0, 48, None).unwrap();
        tx.commit().unwrap();
        cache.accept(prepared);
        page
    };
    let before = read(&mut db, &mut cache);
    assert!(before.items.is_empty());
    std::thread::sleep(Duration::from_secs(4));
    let after = read(&mut db, &mut cache);
    assert_eq!(
        after.items.iter().map(|row| row.id).collect::<Vec<_>>(),
        [FIRST]
    );
    assert_ne!(before.search_revision, after.search_revision);
}

#[test]
fn auto_number_settings_round_trip_through_the_shared_column_operations() {
    use boardcraft_client::{
        AutoNumberSettings, CellValue, ColumnKind, ColumnState, CreateColumn, EditClient,
        SetColumnState,
    };

    let f = Fixture::with_titles(["First", "Second"]);
    let actor = f.seed_account("number-owner", "password", Role::Owner);
    f.set_creator(actor);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Visible',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "number-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let column = Uuid::new_v4();
    let mut draft = CreateColumn {
        id: column,
        board_revision: client
            .read_column_structure(f.board)
            .unwrap()
            .board_revision,
        column_revision: 0,
        title: "Auto number".into(),
        kind: ColumnKind::AutoNumber,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let created = client.create_column(f.board, &draft).unwrap();
    let definition = created
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(definition.auto_number, Some(AutoNumberSettings::default()));

    draft.board_revision = created.board_revision;
    draft.column_revision = definition.revision;
    draft.auto_number = Some(AutoNumberSettings {
        across_board: true,
        descending: true,
        prefix: "  🪵- ".into(),
    });
    let saved = client.create_column(f.board, &draft).unwrap();
    let reopened = client.read_column_structure(f.board).unwrap();
    assert_eq!(reopened.columns, saved.columns);
    assert_eq!(
        reopened
            .columns
            .iter()
            .find(|entry| entry.id == column)
            .unwrap()
            .auto_number,
        draft.auto_number
    );
    let window = client.read_main_table_window(f.board, 0, 1).unwrap();
    assert_eq!(window.columns.columns, reopened.columns);
    assert_eq!(
        window
            .columns
            .cells
            .iter()
            .find(|cell| cell.column_id == column)
            .unwrap()
            .value,
        CellValue::AutoNumber("  🪵- 2".into())
    );

    let hidden = client
        .set_column_state(
            f.board,
            column,
            &SetColumnState {
                board_revision: saved.board_revision,
                state: ColumnState::Hidden,
            },
        )
        .unwrap();
    assert_eq!(hidden.hidden_columns[0].auto_number, draft.auto_number);
}

#[test]
fn dependency_reuses_protected_connections_and_preserves_edges_on_cycle() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, SaveBoardConnections,
    };

    let f = Fixture::with_titles(["Plan", "Approve"]);
    let owner = f.seed_account("dependency-owner", "password", Role::Owner);
    f.seed_account("dependency-editor", "password", Role::Member);
    let workspace = Uuid::new_v4();
    let other_board = Uuid::new_v4();
    let outside = Uuid::new_v4();
    let archived = Uuid::new_v4();
    let excluded = Uuid::new_v4();
    let mut db = f.connect();
    let mut other = Board::new(BoardId::new(other_board).unwrap());
    other
        .add_item(ItemId::new(outside).unwrap(), "Other board item")
        .unwrap();
    store::create_board(&mut db, &other).unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Open',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    for (board, name) in [(f.board, "Planning"), (other_board, "Other board")] {
        db.execute(
            "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,$4,0,'main')",
            &[&board, &owner, &workspace, &name],
        ).unwrap();
    }
    let group: String = db
        .query_one("SELECT group_id FROM board_items WHERE id=$1", &[&FIRST])
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position,state) VALUES($1,$2,$3,'Archived parent',100,1)",
        &[&archived, &f.board, &group],
    ).unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position,parent_item_id) VALUES($1,$2,$3,'Excluded child',101,$4)",
        &[&excluded, &f.board, &group, &archived],
    ).unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let owner_token = sign_in(&f.schema.config, "dependency-owner", "password").unwrap();
    let editor_token = sign_in(&f.schema.config, "dependency-editor", "password").unwrap();
    let client = EditClient::with_bearer(host.port, owner_token.encoded()).unwrap();
    let editor = EditClient::with_bearer(host.port, editor_token.encoded()).unwrap();
    let column = Uuid::new_v4();
    let mut draft = CreateColumn {
        id: column,
        board_revision: client
            .read_column_structure(f.board)
            .unwrap()
            .board_revision,
        column_revision: 0,
        title: "Dependency".into(),
        kind: ColumnKind::Dependency,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    assert_eq!(
        editor.create_column(f.board, &draft),
        Err(EditError::PermissionDenied)
    );
    let accepted = client.create_column(f.board, &draft).unwrap();
    let definition = accepted
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    let config = definition.connection_config.as_ref().unwrap();
    assert_eq!(config.board_ids, vec![f.board]);
    assert!(config.allow_multiple);
    let raw = gql(
        host.port,
        Some(editor_token.encoded()),
        json!({
            "query":"query($board:UUID!){columns(boardId:$board){columns{id kind}}}",
            "variables":{"board":f.board}
        }),
    );
    let kinds = payload(&json_body(&raw), "columns");
    assert!(
        kinds["columns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == column.to_string() && entry["kind"] == "DEPENDENCY")
    );

    draft.id = Uuid::new_v4();
    draft.title = "Another dependency".into();
    draft.board_revision = accepted.board_revision;
    assert_eq!(
        client.create_column(f.board, &draft),
        Err(EditError::DependencyExists)
    );
    assert_eq!(client.read_columns(f.board).unwrap(), accepted);
    let choices = editor
        .connection_items(f.board, column, f.board, "", 0)
        .unwrap();
    assert!(choices.items.iter().any(|item| item.id == SECOND));
    assert!(!choices.items.iter().any(|item| item.id == excluded));
    assert_eq!(
        editor.connection_items(f.board, column, other_board, "", 0),
        Err(EditError::InvalidDraft)
    );

    let original = editor.connection_cell(f.board, column, FIRST).unwrap();
    for invalid in [outside, excluded] {
        assert_eq!(
            editor.save_connections(
                f.board,
                column,
                FIRST,
                &SaveBoardConnections::new(
                    original.item_revision,
                    original.column_revision,
                    vec![invalid]
                )
            ),
            Err(EditError::InvalidDraft)
        );
    }
    let link = editor
        .save_connections(
            f.board,
            column,
            FIRST,
            &SaveBoardConnections::new(
                original.item_revision,
                original.column_revision,
                vec![SECOND],
            ),
        )
        .unwrap();
    assert_eq!(link.item_revision, original.item_revision + 1);
    assert_eq!(link.links[0].item_id, SECOND);
    let reverse_original = editor.connection_cell(f.board, column, SECOND).unwrap();
    let reverse = SaveBoardConnections::new(
        reverse_original.item_revision,
        reverse_original.column_revision,
        vec![FIRST],
    );
    assert_eq!(
        editor.save_connections(f.board, column, SECOND, &reverse),
        Err(EditError::DependencyCycle)
    );
    let raw = gql(
        host.port,
        Some(editor_token.encoded()),
        json!({
            "query":"mutation($board:UUID!,$column:UUID!,$item:UUID!,$input:String!){saveBoardConnections(boardId:$board,columnId:$column,itemId:$item,input:$input){itemRevision}}",
            "variables":{"board":f.board,"column":column,"item":SECOND,"input":serde_json::to_string(&reverse).unwrap()}
        }),
    );
    let rejection = &json_body(&raw)["errors"][0];
    assert_eq!(
        rejection["message"],
        "This dependency would create a cycle. Choose another item."
    );
    assert_eq!(rejection["extensions"]["code"], "dependency_cycle");
    assert_eq!(
        editor.save_connections(
            f.board,
            column,
            SECOND,
            &SaveBoardConnections::new(
                reverse_original.item_revision,
                reverse_original.column_revision,
                vec![SECOND]
            )
        ),
        Err(EditError::DependencyCycle)
    );
    assert_eq!(
        editor.connection_cell(f.board, column, SECOND).unwrap(),
        reverse_original
    );
    assert_eq!(
        editor.connection_cell(f.board, column, FIRST).unwrap(),
        link
    );
    assert_eq!(
        editor.save_cell(
            f.board,
            column,
            FIRST,
            &CellEdit {
                revision: link.item_revision,
                value: CellValue::Dependency(link.clone()),
            }
        ),
        Err(EditError::InvalidDraft)
    );

    let window = editor.read_main_table_window(f.board, 0, 1).unwrap();
    let preview = editor.connection_preview(f.board, FIRST).unwrap();
    for table in [window.columns, preview.columns] {
        assert!(table.cells.iter().any(|cell| cell.item_id == FIRST
            && cell.column_id == column
            && cell.value == CellValue::Dependency(link.clone())));
    }
}

#[test]
fn mirror_reads_and_edits_only_authorized_linked_targets() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, MirrorNumbers,
        MirrorSettings, MirrorTarget,
    };

    let f = Fixture::with_titles(["Mirrored row", "Unlinked row"]);
    let owner = f.seed_account("mirror-owner", "password", Role::Owner);
    let target_owner = f.seed_account("target-owner", "password", Role::Owner);
    let viewer = f.seed_account("mirror-viewer", "password", Role::Viewer);
    let workspace = Uuid::new_v4();
    let target_board = Uuid::new_v4();
    let input = Uuid::new_v4();
    let first_target = Uuid::new_v4();
    let second_target = Uuid::new_v4();
    let connection = Uuid::new_v4();
    let mut db = f.connect();
    let mut target = Board::new(BoardId::new(target_board).unwrap());
    for (item, name) in [
        (first_target, "Private first"),
        (second_target, "Private second"),
    ] {
        target.add_item(ItemId::new(item).unwrap(), name).unwrap();
    }
    store::create_board(&mut db, &target).unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    for (id, creator, name, kind) in [
        (f.board, owner, "Mirrors", "main"),
        (target_board, target_owner, "Private targets", "private"),
    ] {
        db.execute(
            "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,$4,0,$5)",
            &[&id, &creator, &workspace, &name, &kind],
        ).unwrap();
    }
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&target_board, &owner],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,connected_board_ids) VALUES($1,$2,'Related','connect_boards',0,$3)",
        &[&f.board, &connection, &vec![target_board]],
    ).unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Private total','number',0)",
        &[&target_board, &input],
    ).unwrap();
    for (item, value) in [(first_target, "4"), (second_target, "8")] {
        db.execute(
            "INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)",
            &[&f.board, &connection, &FIRST, &item],
        ).unwrap();
        db.execute(
            "INSERT INTO item_cells(board_id,column_id,item_id,kind,number_value,revision) VALUES($1,$2,$3,'number',$4::text::numeric,1)",
            &[&target_board, &input, &item, &value],
        ).unwrap();
    }
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let owner_token = sign_in(&f.schema.config, "mirror-owner", "password").unwrap();
    let viewer_token = sign_in(&f.schema.config, "mirror-viewer", "password").unwrap();
    let client = EditClient::with_bearer(host.port, owner_token.encoded()).unwrap();
    let reader = EditClient::with_bearer(host.port, viewer_token.encoded()).unwrap();
    let choices = client.mirror_choices(f.board, connection).unwrap();
    assert_eq!(choices[0].id, target_board);
    let choice = choices[0]
        .columns
        .iter()
        .find(|column| column.id == input)
        .unwrap();
    assert_eq!(choice.kind, ColumnKind::Number);
    assert!(
        reader
            .mirror_choices(f.board, connection)
            .unwrap()
            .is_empty()
    );

    let id = Uuid::new_v4();
    let mut draft = CreateColumn {
        id,
        board_revision: client
            .read_column_structure(f.board)
            .unwrap()
            .board_revision,
        column_revision: 0,
        title: "Average cost".into(),
        kind: ColumnKind::Mirror,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let blank = client.save_column(f.board, &draft).unwrap();
    let definition = blank.columns.iter().find(|column| column.id == id).unwrap();
    assert_eq!(definition.mirror, None);
    draft.board_revision = blank.board_revision;
    draft.column_revision = definition.revision;
    draft.mirror = Some(MirrorSettings {
        connection_column_id: connection,
        targets: vec![MirrorTarget {
            board_id: target_board,
            column_id: input,
        }],
        numbers: MirrorNumbers::Average,
        done_only: false,
    });
    let accepted = client.save_column(f.board, &draft).unwrap();
    let definition = accepted
        .columns
        .iter()
        .find(|column| column.id == id)
        .unwrap();
    assert_eq!(definition.mirror, draft.mirror);
    let result = |table: boardcraft_client::ColumnTable| {
        let cell = table
            .cells
            .into_iter()
            .find(|cell| cell.column_id == id && cell.item_id == FIRST)
            .unwrap();
        let CellValue::Mirror(value) = cell.value else {
            panic!("typed Mirror value")
        };
        value
    };
    let value = result(accepted.clone());
    assert_eq!(value.kind, Some(ColumnKind::Number));
    assert_eq!(value.number_result.as_deref(), Some("6"));
    assert_eq!(value.values.len(), 2);
    let source_preview = client.connection_preview(f.board, FIRST).unwrap();
    assert_eq!(result(source_preview.columns), value);
    let mirror_cell = accepted
        .cells
        .iter()
        .find(|cell| cell.column_id == id && cell.item_id == FIRST)
        .unwrap();
    assert_eq!(
        client.save_cell(
            f.board,
            id,
            FIRST,
            &CellEdit {
                revision: mirror_cell.revision,
                value: mirror_cell.value.clone(),
            }
        ),
        Err(EditError::InvalidDraft),
    );

    let preview = client
        .connection_preview(target_board, second_target)
        .unwrap();
    assert!(preview.can_edit);
    let number = preview
        .columns
        .cells
        .iter()
        .find(|cell| cell.column_id == input)
        .unwrap();
    client
        .save_cell(
            target_board,
            input,
            second_target,
            &CellEdit {
                revision: number.revision,
                value: CellValue::Number(Some("14".into())),
            },
        )
        .unwrap();
    let refreshed = client
        .read_main_table_window(f.board, 0, 1)
        .unwrap()
        .columns;
    assert_eq!(result(refreshed).number_result.as_deref(), Some("9"));

    let limited = reader.read_columns(f.board).unwrap();
    assert!(
        limited
            .columns
            .iter()
            .find(|column| column.id == id)
            .unwrap()
            .mirror
            .is_none()
    );
    let value = result(limited);
    assert!(value.values.is_empty());
    assert_eq!(value.number_result, None);
    assert_eq!(
        reader.connection_preview(target_board, second_target),
        Err(EditError::PermissionDenied)
    );
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&target_board, &viewer],
    )
    .unwrap();
    assert!(
        !reader
            .connection_preview(target_board, second_target)
            .unwrap()
            .can_edit
    );
    assert_eq!(
        result(reader.read_columns(f.board).unwrap())
            .number_result
            .as_deref(),
        Some("9")
    );

    let status = client.read_status(target_board).unwrap().column_id;
    db.execute(
        "UPDATE status_labels SET label='Reviewed',color='#456789',is_done=true WHERE column_id=$1 AND key='done'",
        &[&status],
    ).unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)",
        &[&target_board, &status, &first_target],
    ).unwrap();
    draft.board_revision = accepted.board_revision;
    draft.column_revision = definition.revision;
    draft.mirror.as_mut().unwrap().targets[0].column_id = status;
    for done_only in [false, true] {
        draft.mirror.as_mut().unwrap().done_only = done_only;
        let accepted = client.save_column(f.board, &draft).unwrap();
        draft.board_revision = accepted.board_revision;
        draft.column_revision = accepted
            .columns
            .iter()
            .find(|column| column.id == id)
            .unwrap()
            .revision;
        let projected = result(accepted);
        assert_eq!(projected.kind, Some(ColumnKind::Status));
        assert_eq!(projected.done_only, done_only);
        assert_eq!(projected.values.len(), 2);
        let done = projected
            .values
            .iter()
            .find(|value| value.item_id == first_target)
            .unwrap();
        assert_eq!(
            (done.text.as_deref(), done.color.as_deref(), done.done),
            (Some("Reviewed"), Some("#456789"), true)
        );
        let empty = projected
            .values
            .iter()
            .find(|value| value.item_id == second_target)
            .unwrap();
        assert_eq!(
            (empty.text.as_deref(), empty.color.as_deref(), empty.done),
            (Some(""), Some("#c4c4c4"), false)
        );
    }

    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1 AND account_id=$2",
        &[&target_board, &owner],
    )
    .unwrap();
    // Owners retain access independently of the subscription. A Viewer
    // must lose both target metadata and projected values on removal.
    client.save_column(f.board, &draft).unwrap();
    assert!(
        !result(client.read_columns(f.board).unwrap())
            .values
            .is_empty()
    );
    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1 AND account_id=$2",
        &[&target_board, &viewer],
    )
    .unwrap();
    let masked = reader.read_columns(f.board).unwrap();
    assert!(
        masked
            .columns
            .iter()
            .find(|column| column.id == id)
            .unwrap()
            .mirror
            .is_none()
    );
    assert!(result(masked).values.is_empty());
}

#[test]
fn item_import_keeps_private_uploads_and_replays_a_browser_apply_receipt() {
    use boardcraft_client::{
        EditClient, EditError, ItemImportConfig, ItemImportDuplicates, ItemImportError,
        ItemImportReceipt, ItemImportRecord, ItemImportState, gql, item_import_upload_path,
    };

    let f = Fixture::with_titles(["Review", "Existing"]);
    let owner = f.seed_account("import-owner", "password", Role::Owner);
    f.seed_account("other-import-owner", "password", Role::Owner);
    f.seed_account("import-member", "password", Role::Member);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Open',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,'Planning',0,'main')",
        &[&f.board, &owner, &workspace],
    ).unwrap();
    let board = BoardId::new(f.board).unwrap();
    let host = Host::start_with_navigation(&f.schema.config, board).unwrap();
    let web = Host::start_web_api(&f.schema.config, board).unwrap();
    let port = host.port;
    let client = |name| {
        let token = sign_in(&f.schema.config, name, "password").unwrap();
        EditClient::with_bearer(port, token.encoded()).unwrap()
    };
    let owner_client = client("import-owner");
    let member = client("import-member");
    let other = client("other-import-owner");
    let id = Uuid::new_v4();
    let csv = "Item,Notes\nReview,__boardcraft_json__123\nImported,Literal";
    let file_name = "in + &.csv";
    assert_eq!(
        member.upload_item_import(f.board, id, file_name, csv.as_bytes()),
        Err(ItemImportError::Request(EditError::PermissionDenied))
    );
    assert_eq!(
        owner_client.upload_item_import(f.board, id, "in.xlsx", b"spreadsheet"),
        Err(ItemImportError::Rejected(
            "Cannot read this Excel workbook. Save a new unencrypted XLSX file and retry.".into()
        ))
    );
    let workbook = boardcraft_board::history::search_workbook(&[(
        "Tasks".into(),
        vec![vec!["Name".into()], vec!["Review".into()]],
    )])
    .unwrap();
    let preview = owner_client
        .upload_item_import(f.board, Uuid::new_v4(), "tasks.xlsx", &workbook)
        .unwrap()
        .preview
        .unwrap();
    assert_eq!(preview.sheet.as_deref(), Some("Tasks"));
    assert_eq!(preview.rows[0][0], "Review");

    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({ "identifier": "import-owner", "password": "password" }).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let web_fields = [
        ("Origin", origin.as_str()),
        ("Boardcraft-Web", &binding),
        ("Cookie", cookie),
    ];
    let path = format!(
        "/web/api{}",
        item_import_upload_path(f.board, id, file_name, csv.len()).unwrap()
    );
    let mime = ("Content-Type", "application/octet-stream");
    let wrong = send(
        web.port,
        "POST",
        &path,
        &[
            ("Origin", "http://localhost"),
            web_fields[1],
            web_fields[2],
            mime,
        ],
        csv,
    );
    assert_eq!(wrong.status, 403);
    let upload = send(
        web.port,
        "POST",
        &path,
        &[web_fields[0], web_fields[1], web_fields[2], mime],
        csv,
    );
    assert_eq!(upload.status, 200);
    let stored: ItemImportRecord = serde_json::from_str(&upload.body).unwrap();
    assert_eq!(stored.file_name, file_name);
    assert_eq!(stored.state, ItemImportState::Uploaded);
    assert_eq!(
        other.read_item_import(f.board, id, 1),
        Err(ItemImportError::Request(EditError::Missing))
    );
    assert!(other.recent_item_imports(f.board).unwrap().is_empty());
    let preview = owner_client
        .read_item_import(f.board, id, 1)
        .unwrap()
        .preview
        .unwrap();
    assert_eq!(preview.rows[0][1], "__boardcraft_json__123");
    let config = ItemImportConfig {
        sheet: None,
        board_revision: owner_client.read_main_table(f.board).unwrap().revision(),
        group_id: None,
        header_row: 1,
        item_name_index: 0,
        duplicates: ItemImportDuplicates::Skip,
        match_column_id: "$name".into(),
        columns: Vec::new(),
    };
    let ready = owner_client
        .validate_item_import(f.board, id, stored.revision, &config)
        .unwrap();
    assert_eq!(ready.state, ItemImportState::Ready);
    assert_eq!(ready.configuration, Some(config));
    assert!(matches!(
        owner_client.apply_item_import(f.board, id, stored.revision),
        Err(ItemImportError::Conflict(_))
    ));

    let apply_path = format!(
        "/navigation/item-imports/{}/{id}/apply?revision={}",
        f.board, ready.revision
    );
    let call = gql::translate("POST", &apply_path, None).unwrap();
    let reply = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &web_fields,
        &json!({ "query": call.document, "variables": call.variables }).to_string(),
    );
    assert_eq!(reply.status, 200);
    let (completed, _): (ItemImportRecord, _) =
        gql::decode_item_import(&call, &json_body(&reply)).unwrap();
    assert_eq!(
        completed.receipt,
        Some(ItemImportReceipt {
            added: 1,
            updated: 0,
            skipped: 1,
            updated_item: None,
        })
    );
    assert_eq!(
        owner_client
            .apply_item_import(f.board, id, ready.revision)
            .unwrap(),
        completed
    );
    let new_count: i64 = db
        .query_one(
            "SELECT count(*) FROM board_items WHERE board_id=$1 AND title='Imported'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    assert_eq!(new_count, 1);
}

#[test]
fn account_zip_inbox_publishes_only_complete_owner_uploads() {
    use boardcraft_client::EditClient;
    let f = Fixture::with_titles(["Review", "Existing"]);
    let owner = f.seed_account("zip-owner", "password", Role::Owner);
    f.seed_account("zip-member", "password", Role::Member);
    f.set_creator(owner);
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let client = |name| {
        let token = sign_in(&f.schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let admin = client("zip-owner");
    let member = client("zip-member");
    let id = Uuid::new_v4();
    let name = format!("test-{id}.zip");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/account-inbox")
        .join(&name);
    let chunk = |client: &EditClient, offset, bytes, cancel| {
        client.upload_monday_account_chunk(id, name.clone(), offset, 1_048_598, bytes, cancel)
    };
    assert!(member.monday_account_catalog().is_err());
    assert!(chunk(&member, 0, vec![0], false).is_err());
    assert!(
        admin
            .upload_monday_account_chunk(id, "../bad.zip".into(), 0, 1, vec![0], false)
            .is_err()
    );
    assert!(chunk(&admin, 0, vec![0; 32], false).unwrap().is_empty());
    assert!(
        !admin
            .monday_account_catalog()
            .unwrap()
            .files
            .contains(&name)
    );
    assert!(chunk(&admin, 33, vec![1], false).is_err());
    chunk(&admin, 32, vec![], true).unwrap();
    assert!(chunk(&admin, 32, vec![1], false).is_err());
    assert!(
        chunk(&admin, 0, vec![0; 1_048_576], false)
            .unwrap()
            .is_empty()
    );
    let mut end = vec![0; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    let published = chunk(&admin, 1_048_576, end, false).unwrap();
    let catalog = admin.monday_account_catalog();
    let duplicate = chunk(&admin, 0, vec![0], false);
    let length = path.metadata().unwrap().len();
    std::fs::remove_file(path).unwrap();
    assert_eq!(published, name);
    assert_eq!(length, 1_048_598);
    assert!(catalog.unwrap().files.contains(&name));
    assert!(duplicate.is_err());
    assert!(admin.import_monday_account(&name, "demo", false).is_err());
    let history = admin.monday_account_catalog().unwrap().imports;
    assert_eq!(history[0].file_name, name);
    assert_eq!(history[0].state, "Failed");
    assert!(
        history[0]
            .message
            .contains("missing from the server import folder")
    );
    assert!(admin.import_monday_account(&name, "demo", false).is_err());
    let retried = admin.monday_account_catalog().unwrap().imports;
    assert_eq!(retried.len(), 2);
    assert!(
        retried
            .iter()
            .all(|run| run.state == "Failed" && run.subdomain == "demo")
    );
    let details = |client: &EditClient, offset, search: &str| {
        client.monday_account_details(retried[0].id.clone(), true, search.into(), offset)
    };
    assert!(details(&admin, 0, "").is_err());
    assert!(
        admin
            .monday_account_file(retried[0].id.clone(), "file.txt".into())
            .is_err()
    );
    assert!(
        member
            .monday_account_file(retried[0].id.clone(), "file.txt".into())
            .is_err()
    );
    let digest = "A".repeat(64);
    let workspace = boardcraft_board::store::monday::account::AccountArchive::workspace_id(&digest);
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
        VALUES($1,$2,'Imported',0,true,false)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute("INSERT INTO account_import_roster(workspace_id,source_row,profile)
        SELECT $1,n,jsonb_build_object('Name','Reviewer '||n,'Email',n||'@example.invalid','Team','QA')
        FROM generate_series(1,101) n", &[&workspace]).unwrap();
    db.execute(
        "UPDATE account_import_runs SET state='Completed',archive_digest=$1 WHERE id::text=$2",
        &[&digest, &retried[0].id],
    )
    .unwrap();
    assert!(details(&member, 0, "").is_err());
    assert!(details(&admin, 0, "").unwrap().more);
    let last = details(&admin, 100, "").unwrap();
    assert!(!last.more);
    assert_eq!(last.rows.len(), 1);
    assert_eq!(last.rows[0].title, "Reviewer 101");
    assert_eq!(last.rows[0].fields, ["Team: QA"]);
    assert_eq!(details(&admin, 0, "REVIEWER 101").unwrap().rows.len(), 1);
    #[cfg(windows)]
    {
        // XLSX is itself a ZIP, with a predictable XML member.
        let bytes = boardcraft_board::history::search_workbook(&[(
            "QA".into(),
            vec![vec!["Streamed sample".into()]],
        )])
        .unwrap();
        let digest = id.simple().to_string().to_uppercase().repeat(2);
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/account-archives");
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join(format!("{digest}.zip"));
        std::fs::write(&archive, bytes).unwrap();
        db.execute(
            "UPDATE account_import_runs SET archive_digest=$1 WHERE id::text=$2",
            &[&digest, &retried[0].id],
        )
        .unwrap();
        let target = std::env::temp_dir().join(format!("{id}.xml"));
        let fetch = |client: &EditClient| {
            client.save_account_entry(
                retried[0].id.clone(),
                "xl/worksheets/sheet1.xml".into(),
                target.clone(),
            )
        };
        let denied = fetch(&member);
        let saved = fetch(&admin);
        std::fs::remove_file(archive).unwrap();
        assert!(denied.is_err());
        saved.unwrap();
        let xml = std::fs::read_to_string(&target).unwrap();
        std::fs::remove_file(target).unwrap();
        assert!(xml.contains("Streamed sample"));
    }
}

#[test]
fn item_import_adds_and_updates_in_an_existing_group_beyond_the_legacy_grid_limit() {
    use boardcraft_client::{
        CellValue, EditClient, ItemImportColumn, ItemImportConfig, ItemImportDuplicates,
        ItemImportReceipt, ItemImportRecord, ItemImportState, gql,
    };

    let f = Fixture::with_titles(["Review", "Existing"]);
    let owner = f.seed_account("import-owner", "password", Role::Owner);
    f.set_creator(owner);
    let workspace = Uuid::new_v4();
    let approved = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Open',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Planning',position=0 WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,position,title)
         SELECT gen_random_uuid(),$1,'main',n+100,'Existing '||n FROM generate_series(1,500) n",
        &[&f.board],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES ($1,$2,'Approved','checkbox',1)",
        &[&f.board, &approved],
    )
    .unwrap();

    let board = BoardId::new(f.board).unwrap();
    let host = Host::start_with_navigation(&f.schema.config, board).unwrap();
    let token = sign_in(&f.schema.config, "import-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let before = client.read_main_table_structure(f.board).unwrap();
    assert_eq!(before.groups()[0].item_count(), 502);
    db.execute(
        "INSERT INTO account_import_progress(owner_id,stage) VALUES($1,'Reading ZIP')",
        &[&owner],
    )
    .unwrap();
    assert_eq!(
        client.monday_account_progress(false, Some(true)).unwrap(),
        "Paused · Reading ZIP"
    );
    assert_eq!(
        client.monday_account_progress(false, None).unwrap(),
        "Paused · Reading ZIP"
    );
    assert_eq!(
        client.monday_account_progress(false, Some(false)).unwrap(),
        "Reading ZIP"
    );
    db.execute(
        "DELETE FROM account_import_progress WHERE owner_id=$1",
        &[&owner],
    )
    .unwrap();
    let id = Uuid::new_v4();
    let uploaded = client
        .upload_item_import(f.board, id, "add.csv", b"Item,Approved\nImported,yes")
        .unwrap();
    let config = ItemImportConfig {
        sheet: None,
        board_revision: before.revision(),
        group_id: Some("main".into()),
        header_row: 1,
        item_name_index: 0,
        duplicates: ItemImportDuplicates::Add,
        match_column_id: "$name".into(),
        columns: vec![ItemImportColumn {
            source_index: 1,
            column_id: Some(approved),
            create_column: false,
            date_format: "iso".into(),
            number_format: "dot".into(),
            people: Vec::new(),
        }],
    };
    let ready = client
        .validate_item_import(f.board, id, uploaded.revision, &config)
        .unwrap();
    assert_eq!(ready.state, ItemImportState::Ready);

    let destination = Uuid::new_v4();
    let sheet = client
        .upload_item_import(
            f.board,
            destination,
            "board.csv",
            b"Item,Notes\nFirst,check",
        )
        .unwrap();
    let mut mapping = config.clone();
    mapping.board_revision = 0;
    mapping.group_id = None;
    mapping.columns[0].column_id = None;
    mapping.columns[0].create_column = true;
    let review = client
        .validate_item_import_target(
            f.board,
            destination,
            sheet.revision,
            &mapping,
            Some("Imported board"),
        )
        .unwrap();
    assert_eq!(review.state, ItemImportState::Ready);
    assert!(
        db.query_opt("SELECT 1 FROM boards WHERE id=$1", &[&destination])
            .unwrap()
            .is_none()
    );
    for _ in 0..2 {
        let result = client
            .apply_item_import(f.board, destination, review.revision)
            .unwrap();
        assert_eq!(result.receipt.unwrap().added, 1);
    }
    assert_eq!(db.query_one("SELECT count(*) FROM board_policies b JOIN board_items i USING(board_id)
        WHERE b.board_id=$1 AND b.workspace_id=$2 AND b.kind='private' AND b.name='Imported board' AND i.title='First'",
        &[&destination,&workspace]).unwrap().get::<_,i64>(0), 1);

    let web = Host::start_web_api(&f.schema.config, board).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({ "identifier": "import-owner", "password": "password" }).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let apply_web = |id: Uuid, revision: i64| -> ItemImportRecord {
        let path = format!(
            "/navigation/item-imports/{}/{id}/apply?revision={revision}",
            f.board
        );
        let call = gql::translate("POST", &path, None).unwrap();
        let reply = send(
            web.port,
            "POST",
            "/web/api/graphql",
            &[
                ("Origin", &origin),
                ("Boardcraft-Web", &binding),
                ("Cookie", cookie),
            ],
            &json!({ "query": call.document, "variables": call.variables }).to_string(),
        );
        assert_eq!(reply.status, 200);
        gql::decode_item_import(&call, &json_body(&reply))
            .unwrap()
            .0
    };
    let completed = apply_web(id, ready.revision);
    assert_eq!(completed.state, ItemImportState::Completed);
    assert_eq!(
        completed.receipt,
        Some(ItemImportReceipt {
            added: 1,
            updated: 0,
            skipped: 0,
            updated_item: None,
        })
    );
    assert_eq!(
        client
            .apply_item_import(f.board, id, ready.revision)
            .unwrap(),
        completed
    );

    let after = client.read_main_table_structure(f.board).unwrap();
    assert_eq!(
        (after.revision(), after.groups().len()),
        (before.revision() + 1, 1)
    );
    assert_eq!(after.groups()[0].id(), "main");
    assert_eq!(after.groups()[0].item_count(), 503);
    let tail = client.read_main_table_window(f.board, 501, 3).unwrap();
    assert_eq!(tail.board_revision, after.revision());
    let [previous, imported] = tail.items.as_slice() else {
        panic!("expected the previous final row and the new item");
    };
    assert_eq!(previous.title, "Existing 500");
    assert_eq!(imported.title, "Imported");
    assert!(tail.columns.cells.iter().any(|cell| {
        cell.item_id == imported.id
            && cell.column_id == approved
            && cell.value == CellValue::Checkbox(Some(true))
    }));

    let update = Uuid::new_v4();
    let uploaded = client
        .upload_item_import(
            f.board,
            update,
            "update.tsv",
            b"Item\tApproved\nImported\tno",
        )
        .unwrap();
    let config = ItemImportConfig {
        board_revision: after.revision(),
        duplicates: ItemImportDuplicates::Update,
        ..config
    };
    let ready = client
        .validate_item_import(f.board, update, uploaded.revision, &config)
        .unwrap();
    assert_eq!(ready.state, ItemImportState::Ready);
    let completed = apply_web(update, ready.revision);
    assert_eq!(completed.state, ItemImportState::Completed);
    assert_eq!(
        completed.receipt,
        Some(ItemImportReceipt {
            added: 0,
            updated: 1,
            skipped: 0,
            updated_item: Some(imported.id),
        })
    );
    assert_eq!(
        client.read_item_import(f.board, update, 1).unwrap(),
        completed
    );
    assert_eq!(
        client
            .apply_item_import(f.board, update, ready.revision)
            .unwrap(),
        completed
    );
    let structure = client.read_main_table_structure(f.board).unwrap();
    assert_eq!(structure.revision(), after.revision());
    assert_eq!(structure.groups()[0].item_count(), 503);
    let row = client.read_main_table_window(f.board, 502, 1).unwrap();
    assert_eq!(row.board_revision, tail.board_revision);
    assert_eq!(row.items[0].id, imported.id);
    assert_eq!(row.items[0].revision, imported.revision + 1);
    assert!(row.columns.cells.iter().any(|cell| {
        cell.item_id == imported.id
            && cell.column_id == approved
            && cell.value == CellValue::Checkbox(Some(false))
    }));
    let legacy: ItemImportReceipt =
        serde_json::from_value(json!({"added": 0, "updated": 1, "skipped": 0})).unwrap();
    assert_eq!(legacy.updated_item, None);
}

#[test]
fn extraction_suggests_without_writing_and_requires_current_revisions_to_save() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, ColumnSaveError, CreateColumn, EditClient, EditError,
        ExtractionError, ExtractionMode, ExtractionRequest, ExtractionSettings, SaveExtractedValue,
    };

    let f = Fixture::with_titles(["Reach plan@example.com, backup@example.org", "No address"]);
    let owner = f.seed_account("extraction-owner", "password", Role::Owner);
    f.seed_account("extraction-viewer", "password", Role::Viewer);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Open',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,'Planning',0,'main')",
        &[&f.board, &owner, &workspace],
    ).unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let owner_token = sign_in(&f.schema.config, "extraction-owner", "password").unwrap();
    let viewer_token = sign_in(&f.schema.config, "extraction-viewer", "password").unwrap();
    let client = EditClient::with_bearer(host.port, owner_token.encoded()).unwrap();
    let viewer = EditClient::with_bearer(host.port, viewer_token.encoded()).unwrap();
    let availability = client.extraction_availability().unwrap();
    assert!(!availability.ai_configured);
    assert_eq!(
        availability.message,
        store::EXTRACTION_NOT_CONFIGURED_MESSAGE
    );
    assert_eq!(
        viewer.extraction_availability(),
        Err(EditError::PermissionDenied)
    );

    let column = Uuid::new_v4();
    let mut draft = CreateColumn {
        id: column,
        board_revision: client
            .read_column_structure(f.board)
            .unwrap()
            .board_revision,
        column_revision: 0,
        title: "Emails".into(),
        kind: ColumnKind::ExtractInfo,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: Some(ExtractionSettings {
            source_column_id: Uuid::nil(),
            mode: ExtractionMode::NamedField,
            instructions: String::new(),
        }),
        labels: None,
    };
    assert_eq!(
        client.save_column(f.board, &draft),
        Err(ColumnSaveError::ExtractionInvalid(
            "Enter the field name or AI extraction instructions.".into()
        ))
    );
    draft.extraction.as_mut().unwrap().mode = ExtractionMode::Email;
    let before = client.save_column(f.board, &draft).unwrap();
    let column_before = before
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(column_before.extraction, draft.extraction);
    let first = before
        .cells
        .iter()
        .find(|cell| cell.column_id == column && cell.item_id == FIRST)
        .unwrap();
    let second = before
        .cells
        .iter()
        .find(|cell| cell.column_id == column && cell.item_id == SECOND)
        .unwrap();
    assert_eq!(first.value, CellValue::ExtractInfo(None));
    let request = ExtractionRequest {
        expected_revision: first.revision,
        expected_column_revision: column_before.revision,
    };
    assert_eq!(
        viewer.run_column_extraction(f.board, FIRST, column, &request),
        Err(ExtractionError::Edit(EditError::PermissionDenied))
    );
    let no_match = client
        .run_column_extraction(
            f.board,
            SECOND,
            column,
            &ExtractionRequest {
                expected_revision: second.revision,
                ..request.clone()
            },
        )
        .unwrap();
    assert!(!no_match.found && no_match.text.is_empty());
    let result = client
        .run_column_extraction(f.board, FIRST, column, &request)
        .unwrap();
    assert!(result.found);
    assert_eq!(result.source_name, "Item");
    assert_eq!(result.text, "plan@example.com, backup@example.org");
    assert_eq!(client.read_columns(f.board).unwrap(), before);

    let mut save = SaveExtractedValue {
        expected_revision: result.item_revision,
        expected_column_revision: result.column_revision,
        text: "Reviewed@example.com".into(),
    };
    assert_eq!(
        viewer.save_extracted_value(f.board, FIRST, column, &save),
        Err(ExtractionError::Edit(EditError::PermissionDenied))
    );
    let manual = client
        .save_cell(
            f.board,
            column,
            FIRST,
            &CellEdit {
                revision: first.revision,
                value: CellValue::ExtractInfo(Some("Manual value".into())),
            },
        )
        .unwrap();
    assert_eq!(
        manual.value,
        CellValue::ExtractInfo(Some("Manual value".into()))
    );
    let stale = "The item or extraction settings changed. Reload and run extraction again before saving; your suggested value is retained.";
    assert_eq!(
        client.save_extracted_value(f.board, FIRST, column, &save),
        Err(ExtractionError::Conflict(stale.into()))
    );
    let refreshed = client
        .run_column_extraction(
            f.board,
            FIRST,
            column,
            &ExtractionRequest {
                expected_revision: manual.revision,
                ..request
            },
        )
        .unwrap();
    assert_eq!(refreshed.text, result.text);
    save.expected_revision = refreshed.item_revision;
    let reviewed = client
        .save_extracted_value(f.board, FIRST, column, &save)
        .unwrap();
    assert_eq!(reviewed.revision, manual.revision + 1);
    assert_eq!(reviewed.value, CellValue::ExtractInfo(Some(save.text)));
    let projected = client.read_main_table_window(f.board, 0, 1).unwrap();
    assert!(projected.columns.cells.contains(&reviewed));
    assert!(
        client
            .item_activity(f.board, FIRST)
            .unwrap()
            .iter()
            .any(|entry| entry.field == "Emails" && entry.after == "Reviewed@example.com")
    );

    draft.board_revision = before.board_revision;
    draft.column_revision = column_before.revision;
    let settings = draft.extraction.as_mut().unwrap();
    settings.mode = ExtractionMode::Ai;
    settings.instructions = "Find the addresses".into();
    let configured = client.save_column(f.board, &draft).unwrap();
    let column_revision = configured
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap()
        .revision;
    assert_eq!(
        client.run_column_extraction(
            f.board,
            FIRST,
            column,
            &ExtractionRequest {
                expected_revision: reviewed.revision,
                expected_column_revision: column_revision,
            }
        ),
        Err(ExtractionError::Rejected(availability.message))
    );
    assert_eq!(client.read_columns(f.board).unwrap(), configured);
}

#[test]
fn time_tracking_preserves_history_revisions_and_rule_messages() {
    use boardcraft_client::{
        CellEdit, CellValue, ChangeTimeSession, ColumnKind, ColumnState, CreateColumn, EditClient,
        EditError, SetColumnState, TimeSessionAction, TimeSessionOutcome,
    };

    let f = Fixture::with_titles(["Track this", "Other"]);
    let owner = f.seed_account("timer-owner", "password", Role::Owner);
    f.seed_account("timer-viewer", "password", Role::Viewer);
    let workspace = Uuid::new_v4();
    let column = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,'Work',0,'main')",
        &[&f.board, &owner, &workspace],
    ).unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let owner_token = sign_in(&f.schema.config, "timer-owner", "password").unwrap();
    let viewer_token = sign_in(&f.schema.config, "timer-viewer", "password").unwrap();
    let client = EditClient::with_bearer(host.port, owner_token.encoded()).unwrap();
    let viewer = EditClient::with_bearer(host.port, viewer_token.encoded()).unwrap();
    let table = client
        .create_column(
            f.board,
            &CreateColumn {
                id: column,
                board_revision: client
                    .read_column_structure(f.board)
                    .unwrap()
                    .board_revision,
                column_revision: 0,
                title: "Timer".into(),
                kind: ColumnKind::TimeTracking,
                position: 1,
                width: 160,
                connection_config: None,
                preserve_text_on_connect: false,
                button: None,
                auto_number: None,
                progress_tracking: None,
                done_status_labels: None,
                formula: None,
                mirror: None,
                extraction: None,
                labels: None,
            },
        )
        .unwrap();
    let cell = |table: boardcraft_client::ColumnTable| {
        table
            .cells
            .into_iter()
            .find(|cell| cell.item_id == FIRST && cell.column_id == column)
            .unwrap()
    };
    let read_value = |value| {
        let CellValue::TimeTracking(value) = value else {
            panic!("typed Time tracking value")
        };
        value
    };
    let accepted = |outcome| {
        let TimeSessionOutcome::Accepted(cell) = outcome else {
            panic!("accepted timer change: {outcome:?}")
        };
        cell
    };
    let baseline = cell(table);
    assert_eq!(read_value(baseline.value).completed_seconds, 0);
    let change = |input: &ChangeTimeSession| {
        client
            .change_time_session(f.board, FIRST, column, input)
            .unwrap()
    };
    let session_id = Uuid::new_v4();
    let mut draft = ChangeTimeSession {
        session_id,
        action: TimeSessionAction::Start,
        expected_revision: 0,
        start: None,
        end: None,
    };
    assert_eq!(
        viewer.change_time_session(f.board, FIRST, column, &draft),
        Err(EditError::PermissionDenied)
    );
    let started = accepted(change(&draft));
    assert_eq!(started.revision, baseline.revision + 1);
    assert_eq!(accepted(change(&draft)), started);
    let running = read_value(started.value);
    assert_eq!(running.running_id, Some(session_id));
    assert!(running.running_since.as_deref().unwrap().ends_with('Z'));
    assert_eq!(
        change(&ChangeTimeSession {
            session_id: Uuid::new_v4(),
            ..draft.clone()
        }),
        TimeSessionOutcome::Rejected("The timer is already running. Refresh to see it.".into())
    );
    let history = || {
        viewer
            .time_tracking_history(f.board, FIRST, column, 0)
            .unwrap()
            .sessions
    };
    let running_entry = &history()[0];
    assert_eq!(
        (
            running_entry.id,
            running_entry.actor_id,
            running_entry.actor_name.as_str()
        ),
        (session_id, owner, "timer-owner")
    );
    assert_eq!(running_entry.ended_at, None);

    draft.action = TimeSessionAction::Stop;
    let stopped = accepted(change(&draft));
    assert_eq!(stopped.revision, started.revision + 1);
    assert_eq!(accepted(change(&draft)), stopped);
    assert_eq!(read_value(stopped.value.clone()).running_id, None);
    assert_eq!(history()[0].revision, running_entry.revision + 1);
    assert_eq!(
        client.save_cell(
            f.board,
            column,
            FIRST,
            &CellEdit {
                revision: stopped.revision,
                value: stopped.value.clone()
            }
        ),
        Err(EditError::InvalidDraft)
    );

    draft.session_id = Uuid::new_v4();
    draft.action = TimeSessionAction::Add;
    draft.start = Some("2020-01-01T00:00:00.125Z".into());
    draft.end = Some("2019-01-01T00:00:00Z".into());
    assert_eq!(
        change(&draft),
        TimeSessionOutcome::Rejected(
            "Choose a start and end in the past, in chronological order.".into()
        )
    );
    draft.end = Some("2020-01-01T00:01:00.125Z".into());
    let added = accepted(change(&draft));
    assert_eq!(added.revision, stopped.revision + 1);
    assert_eq!(
        read_value(added.value.clone()).completed_seconds,
        read_value(stopped.value).completed_seconds + 60
    );
    assert_eq!(accepted(change(&draft)), added);
    let manual = history()
        .into_iter()
        .find(|entry| entry.id == draft.session_id)
        .unwrap();
    assert!(manual.edited);
    assert!(manual.started_at.ends_with(".125000Z"));

    draft.action = TimeSessionAction::Edit;
    draft.end = Some("2020-01-01T00:02:00.125Z".into());
    assert_eq!(
        change(&draft),
        TimeSessionOutcome::Rejected(
            "Review the latest completed session before changing it.".into()
        )
    );
    draft.expected_revision = manual.revision;
    let edited = accepted(change(&draft));
    assert_eq!(edited.revision, added.revision + 1);
    draft.action = TimeSessionAction::Remove;
    draft.expected_revision += 1;
    let removed = accepted(change(&draft));
    assert_eq!(removed.revision, edited.revision + 1);
    assert_eq!(accepted(change(&draft)), removed);

    db.execute(
        "INSERT INTO time_tracking_sessions(id,board_id,item_id,column_id,actor_id,started_at,ended_at)
         SELECT gen_random_uuid(),$1,$2,$3,$4,'1900-01-01T00:00:00Z','2000-01-01T00:00:00Z' FROM generate_series(1,51)",
        &[&f.board, &FIRST, &column, &owner],
    ).unwrap();
    let first = viewer
        .time_tracking_history(f.board, FIRST, column, 0)
        .unwrap();
    let second = viewer
        .time_tracking_history(f.board, FIRST, column, 50)
        .unwrap();
    assert_eq!((first.sessions.len(), first.has_more), (50, true));
    assert_eq!((second.sessions.len(), second.has_more), (2, false));
    assert!(
        !second
            .sessions
            .iter()
            .any(|entry| first.sessions.iter().any(|first| first.id == entry.id))
    );
    let total: i64 = db.query_one("SELECT floor(sum(EXTRACT(EPOCH FROM ended_at-started_at)))::bigint FROM time_tracking_sessions WHERE board_id=$1 AND item_id=$2 AND column_id=$3", &[&f.board, &FIRST, &column]).unwrap().get(0);
    let window = client
        .read_main_table_window(f.board, 0, 1)
        .unwrap()
        .columns;
    assert!(total > i64::from(i32::MAX));
    assert_eq!(read_value(cell(window).value).completed_seconds, total);

    let captured: i64 = db
        .query_one(
            "SELECT count(*) FROM item_activity WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&f.board, &FIRST, &column],
        )
        .unwrap()
        .get(0);
    assert_eq!(captured, 5);
    assert!(viewer.item_activity(f.board, FIRST).unwrap().is_empty());
    client
        .set_column_state(
            f.board,
            column,
            &SetColumnState {
                board_revision: client
                    .read_column_structure(f.board)
                    .unwrap()
                    .board_revision,
                state: ColumnState::Deleted,
            },
        )
        .unwrap();
    assert!(viewer.item_activity(f.board, FIRST).unwrap().is_empty());
}

#[test]
fn formula_save_preserves_scope_results_and_exact_graphql_rejections() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, ColumnSaveError, ColumnState, CreateColumn, EditClient,
        EditError, FormulaScope, FormulaSettings, FormulaValue, SetColumnState,
    };

    let f = Fixture::with_titles(["Parent", "Subitem"]);
    let owner = f.seed_account("formula-owner", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &owner],
    ).unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &owner, &workspace],
    ).unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$3 WHERE board_id=$1 AND id=$2",
        &[&f.board, &SECOND, &FIRST],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "formula-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let source = Uuid::new_v4();
    let mut draft = CreateColumn {
        id: source,
        board_revision: client
            .read_column_structure(f.board)
            .unwrap()
            .board_revision,
        column_revision: 0,
        title: "Quantity".into(),
        kind: ColumnKind::Number,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let created = client.create_column(f.board, &draft).unwrap();
    let source_cell = created
        .cells
        .iter()
        .find(|cell| cell.column_id == source && cell.item_id == FIRST)
        .unwrap();
    client
        .save_cell(
            f.board,
            source,
            FIRST,
            &CellEdit {
                revision: source_cell.revision,
                value: CellValue::Number(Some("3".into())),
            },
        )
        .unwrap();
    let hidden = client
        .set_column_state(
            f.board,
            source,
            &SetColumnState {
                board_revision: created.board_revision,
                state: ColumnState::Hidden,
            },
        )
        .unwrap();

    let id = Uuid::new_v4();
    let formula = FormulaSettings {
        expression: format!("SUM({{{source}}}, 4) * 2"),
        scope: FormulaScope::ParentItems,
    };
    draft.id = id;
    draft.board_revision = hidden.board_revision;
    draft.title = "Weighted total".into();
    draft.kind = ColumnKind::Formula;
    draft.formula = Some(formula.clone());
    let accepted = client.save_column(f.board, &draft).unwrap();
    let definition = accepted
        .columns
        .iter()
        .find(|column| column.id == id)
        .unwrap();
    assert_eq!(definition.formula.as_ref(), Some(&formula));
    let not_applicable = CellValue::Formula(FormulaValue {
        number_text: None,
        error: None,
        applicable: false,
    });
    let parent = CellValue::Formula(FormulaValue {
        number_text: Some("14".into()),
        error: None,
        applicable: true,
    });
    assert!(
        accepted
            .cells
            .iter()
            .any(|cell| cell.column_id == id && cell.item_id == FIRST && cell.value == parent)
    );
    assert!(accepted.cells.iter().any(|cell| cell.column_id == id
        && cell.item_id == SECOND
        && cell.value == not_applicable));

    draft.board_revision = accepted.board_revision;
    draft.column_revision = definition.revision;
    let missing = Uuid::new_v4();
    for (expression, message) in [
        (
            "(".into(),
            "Enter a number, column reference or supported function at character 2.".into(),
        ),
        (
            format!("{{{missing}}} + 1"),
            format!(
                "Referenced column {missing} is unavailable. Restore it or update the formula."
            ),
        ),
    ] {
        draft.formula = Some(FormulaSettings {
            expression,
            scope: FormulaScope::AllItems,
        });
        assert_eq!(
            client.save_column(f.board, &draft),
            Err(ColumnSaveError::FormulaInvalid(message))
        );
    }
    assert_eq!(
        client.create_column(f.board, &draft),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(client.read_columns(f.board).unwrap(), accepted);

    draft.formula = Some(FormulaSettings {
        expression: "1 / 0".into(),
        scope: FormulaScope::Subitems,
    });
    client.save_column(f.board, &draft).unwrap();
    let window = client.read_main_table_window(f.board, 1, 1).unwrap();
    let column = window
        .columns
        .columns
        .iter()
        .find(|column| column.id == id)
        .unwrap();
    assert_eq!(column.formula, draft.formula);
    let result = window
        .columns
        .cells
        .iter()
        .find(|cell| cell.column_id == id)
        .unwrap();
    assert_eq!(
        (result.item_id, &result.value),
        (
            SECOND,
            &CellValue::Formula(FormulaValue {
                number_text: None,
                error: Some("Division by zero.".into()),
                applicable: true
            })
        )
    );
    assert_eq!(
        client.save_cell(
            f.board,
            id,
            SECOND,
            &CellEdit {
                revision: result.revision,
                value: result.value.clone()
            }
        ),
        Err(EditError::InvalidDraft)
    );
}

#[test]
fn recovery_dialog_searches_pages_and_restores_under_selected_board_access() {
    use boardcraft_client::{
        ColumnState, EditClient, EditError, RecoveryRequest, SetColumnState, TableCommand,
    };

    let f = Fixture::with_titles(["Archived parent", "vendor % & quotes child"]);
    let owner = f.seed_account("recovery-owner", "password", Role::Owner);
    f.seed_account("recovery-viewer", "password", Role::Viewer);
    let workspace = Uuid::new_v4();
    let deleted_column = Uuid::new_v4();
    let hidden_column = Uuid::new_v4();
    let inherited = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,true)",
        &[&workspace, &owner],
    ).unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,'Visible',0,'main')",
        &[&f.board, &owner, &workspace],
    ).unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&f.board, &FIRST],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$3 WHERE board_id=$1 AND id=$2",
        &[&f.board, &SECOND, &FIRST],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(board_id,id,group_id,title,position,state)
         SELECT $1,gen_random_uuid(),'main','vendor % & quotes # '||n,n+10,1 FROM generate_series(1,103) n",
        &[&f.board],
    ).unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active,deleted) VALUES
         ($1,'deleted','Deleted group',1,false,true),($1,'archived','Archived group',2,false,false)",
        &[&f.board],
    ).unwrap();
    db.execute(
        "INSERT INTO board_items(board_id,id,group_id,title,position) VALUES($1,$2,'deleted','Inherited deleted group',0)",
        &[&f.board,&inherited],
    ).unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,state) VALUES
         ($1,$2,'Removed text','text',1,2),($1,$3,'Hidden text','text',2,1)",
        &[&f.board, &deleted_column, &hidden_column],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET source_id='monday-9001' WHERE board_id=$1 AND title='vendor % & quotes # 5'",
        &[&f.board],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "recovery-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let mut request = RecoveryRequest {
        search: "  vendor % & quotes  ".into(),
        ..Default::default()
    };
    let first_page = client.read_recovery(f.board, request.clone()).unwrap();
    assert_eq!(
        (
            first_page.total(),
            first_page.items().len(),
            first_page.item_offset(),
            first_page.has_more()
        ),
        (104, 100, 0, true)
    );
    let child = &first_page.items()[0];
    assert_eq!(child.id(), SECOND);
    assert_eq!(child.parent_name(), Some("Archived parent"));
    assert_eq!(
        child.restore_block_reason(),
        Some("Restore this item's parent first.")
    );
    assert!(!child.is_restorable());
    assert_eq!(
        first_page
            .groups()
            .iter()
            .map(|group| (group.id(), group.is_deleted()))
            .collect::<Vec<_>>(),
        [("deleted", true), ("archived", false)]
    );
    assert_eq!(
        first_page
            .columns()
            .iter()
            .map(|column| {
                (
                    column.id,
                    column.title.as_str(),
                    column.kind.as_str(),
                    column.state,
                )
            })
            .collect::<Vec<_>>(),
        [
            (deleted_column, "Removed text", "text", 2),
            (hidden_column, "Hidden text", "text", 1),
        ]
    );

    request.item_offset = 100;
    let tail = client.read_recovery(f.board, request.clone()).unwrap();
    assert_eq!(
        (
            tail.total(),
            tail.items().len(),
            tail.item_offset(),
            tail.has_more()
        ),
        (104, 4, 100, false)
    );
    let target = &tail.items()[0];
    assert!(target.is_restorable());
    client
        .archive_main_table_item(
            f.board,
            target.id(),
            Uuid::new_v4(),
            tail.revision(),
            target.revision(),
            true,
        )
        .unwrap();
    let retained_query = client.read_recovery(f.board, request.clone()).unwrap();
    assert_eq!(
        (retained_query.total(), retained_query.items().len()),
        (103, 3)
    );
    request.item_offset = 105;
    let past_end = client.read_recovery(f.board, request.clone()).unwrap();
    assert_eq!(
        (
            past_end.total(),
            past_end.items().len(),
            past_end.item_offset(),
            past_end.has_more()
        ),
        (103, 0, 105, false)
    );
    let case_changed = client
        .read_recovery(
            f.board,
            RecoveryRequest {
                search: "VENDOR".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(case_changed.total(), 0);
    assert_eq!(case_changed.columns()[0].id, deleted_column);
    let source_match = client
        .read_recovery(
            f.board,
            RecoveryRequest {
                search: "monday-9001".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(source_match.total(), 1);
    assert_eq!(source_match.items()[0].source_id(), Some("monday-9001"));
    assert_eq!(source_match.items()[0].title(), "vendor % & quotes # 5");
    assert!(matches!(
        client.read_recovery(
            f.board,
            RecoveryRequest {
                item_offset: 100_001,
                ..Default::default()
            }
        ),
        Err(EditError::InvalidDraft)
    ));
    assert!(matches!(
        client.read_recovery(
            f.board,
            RecoveryRequest {
                group_cursor: Some((first_page.revision(), 100)),
                ..Default::default()
            }
        ),
        Err(EditError::Conflict)
    ));
    assert!(matches!(
        client.read_recovery(Uuid::new_v4(), RecoveryRequest::default()),
        Err(EditError::PermissionDenied)
    ));

    let viewer_token = sign_in(&f.schema.config, "recovery-viewer", "password").unwrap();
    let viewer = EditClient::with_bearer(host.port, viewer_token.encoded()).unwrap();
    let read_only = viewer
        .read_recovery(f.board, RecoveryRequest::default())
        .unwrap();
    assert!(!read_only.is_manageable());
    assert!(read_only.items().iter().all(|item| !item.is_restorable()
        && item.restore_block_reason() == Some("Only the development Owner can restore items.")));

    let legacy = client.read_main_table_archive(f.board, None).unwrap();
    assert!(legacy.groups().iter().all(|group| !group.is_deleted()));
    assert!(legacy.items().iter().all(|item| item.id() != SECOND));
    let legacy_trash = client.read_main_table_trash(f.board).unwrap();
    assert_eq!(legacy_trash.groups().len(), 1);
    assert_eq!(legacy_trash.groups()[0].id(), "deleted");
    assert!(legacy_trash.groups()[0].is_deleted());
    let trash = client
        .read_recovery(
            f.board,
            RecoveryRequest {
                trash: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(trash.columns()[0].id, deleted_column);
    assert_eq!(trash.items()[0].id(), inherited);
    assert_eq!(
        trash.items()[0].restore_block_reason(),
        Some("Restore this item's group first.")
    );
    client
        .submit_table(
            f.board,
            TableCommand::Group {
                id: "deleted".into(),
                board_revision: trash.revision(),
                restore: true,
                delete: false,
                move_items_to_group_id: None,
            },
        )
        .unwrap();
    let after = client.read_main_table(f.board).unwrap();
    let restored_group = after
        .groups()
        .iter()
        .find(|group| group.id() == "deleted")
        .unwrap();
    assert_eq!(restored_group.items()[0].id, inherited);
    let emptied = client
        .read_recovery(
            f.board,
            RecoveryRequest {
                trash: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(emptied.items().is_empty());
    client
        .set_column_state(
            f.board,
            hidden_column,
            &SetColumnState {
                board_revision: emptied.revision(),
                state: ColumnState::Active,
            },
        )
        .unwrap();
    let after_hidden = client
        .read_recovery(f.board, RecoveryRequest::default())
        .unwrap();
    assert!(
        after_hidden
            .columns()
            .iter()
            .all(|column| column.id == deleted_column)
    );
    client
        .set_column_state(
            f.board,
            deleted_column,
            &SetColumnState {
                board_revision: after_hidden.revision(),
                state: ColumnState::Active,
            },
        )
        .unwrap();
    let after_both = client
        .read_recovery(f.board, RecoveryRequest::default())
        .unwrap();
    assert!(after_both.columns().is_empty());
}

#[test]
fn archive_restore_advances_board_audit_and_preserves_item_history() {
    use boardcraft_client::{CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError};

    let f = Fixture::with_titles(["First", "Second"]);
    let actor = f.seed_account("archive-owner", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &actor, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'kept','Original group',1,true)",
        &[&f.board],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET group_id='kept' WHERE board_id=$1 AND id=$2",
        &[&f.board, &FIRST],
    )
    .unwrap();

    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "archive-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let audit_column = Uuid::new_v4();
    let state_name_column = Uuid::new_v4();
    let mut revision = client
        .read_column_structure(f.board)
        .unwrap()
        .board_revision;
    for (id, kind, title, position) in [
        (audit_column, ColumnKind::LastUpdated, "Last updated", 1),
        (state_name_column, ColumnKind::Text, "State", 2),
    ] {
        revision = client
            .create_column(
                f.board,
                &CreateColumn {
                    id,
                    board_revision: revision,
                    column_revision: 0,
                    title: title.into(),
                    kind,
                    position,
                    width: 160,
                    connection_config: None,
                    preserve_text_on_connect: false,
                    button: None,
                    auto_number: None,
                    progress_tracking: None,
                    done_status_labels: None,
                    formula: None,
                    mirror: None,
                    extraction: None,
                    labels: None,
                },
            )
            .unwrap()
            .board_revision;
    }
    let saved = client
        .save_cell(
            f.board,
            state_name_column,
            FIRST,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("Retained value".into())),
            },
        )
        .unwrap();
    let item_history = client.item_activity(f.board, FIRST).unwrap();
    assert!(
        item_history
            .iter()
            .any(|entry| entry.field == "State" && entry.after == "Retained value")
    );

    let state_history = |db: &mut postgres::Client, id| {
        db.query(
            "SELECT before_value,after_value,revision,actor_id,
                    to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
             FROM item_activity WHERE board_id=$1 AND item_id=$2 AND field='State' AND column_id IS NULL ORDER BY revision",
            &[&f.board, &id],
        ).unwrap().into_iter().map(|row| (
            row.get::<_, String>(0), row.get::<_, String>(1), row.get::<_, i64>(2),
            row.get::<_, Uuid>(3), row.get::<_, String>(4),
        )).collect::<Vec<_>>()
    };
    let archive_id = Uuid::new_v4();
    for _ in 0..2 {
        client
            .archive_main_table_item(f.board, FIRST, archive_id, revision, saved.revision, false)
            .unwrap();
    }
    let archived = client.read_main_table_archive(f.board, None).unwrap();
    let archived_item = archived
        .items()
        .iter()
        .find(|item| item.id() == FIRST)
        .unwrap();
    assert_eq!(archived_item.group_name(), "Original group");
    assert!(archived_item.is_restorable());
    assert_eq!(
        client.item_activity(f.board, FIRST),
        Err(EditError::Missing)
    );
    let archive_history = state_history(&mut db, FIRST);
    assert_eq!(archive_history.len(), 1);
    assert_eq!(
        (
            &archive_history[0].0[..],
            &archive_history[0].1[..],
            archive_history[0].2,
            archive_history[0].3
        ),
        ("Active", "Archived", archived_item.revision(), actor)
    );

    let restore_id = Uuid::new_v4();
    for _ in 0..2 {
        client
            .archive_main_table_item(
                f.board,
                FIRST,
                restore_id,
                archived.revision(),
                archived_item.revision(),
                true,
            )
            .unwrap();
    }
    let restored = client.read_main_table(f.board).unwrap();
    let original_group = restored
        .groups()
        .iter()
        .find(|group| group.id() == "kept")
        .unwrap();
    assert_eq!(original_group.items()[0].id, FIRST);
    let history = state_history(&mut db, FIRST);
    assert_eq!(history.len(), 2);
    assert_eq!(&history[..1], archive_history.as_slice());
    assert_eq!(
        (
            &history[1].0[..],
            &history[1].1[..],
            history[1].2,
            history[1].3
        ),
        (
            "Archived",
            "Active",
            original_group.items()[0].revision,
            actor
        )
    );
    let columns = client.read_columns(f.board).unwrap();
    assert!(columns.cells.iter().any(|cell| cell.item_id == FIRST
        && cell.column_id == state_name_column
        && cell.value == saved.value));
    assert!(columns.cells.iter().any(|cell| cell.item_id == FIRST && cell.column_id == audit_column
        && matches!(&cell.value, CellValue::LastUpdated(stamp)
            if stamp.at == history[1].4 && stamp.actor_id == Some(actor) && stamp.actor_name == "archive-owner")));
    assert_eq!(client.item_activity(f.board, FIRST).unwrap(), item_history);

    let selected_id = Uuid::new_v4();
    for _ in 0..2 {
        client
            .archive_main_table_selection(f.board, selected_id, restored.revision(), &[(SECOND, 1)])
            .unwrap();
    }
    let selection_history = state_history(&mut db, SECOND);
    assert_eq!(selection_history.len(), 1);
    assert_eq!(
        (
            &selection_history[0].0[..],
            &selection_history[0].1[..],
            selection_history[0].2,
            selection_history[0].3
        ),
        ("Active", "Archived", 2, actor)
    );
}

#[test]
fn manual_group_moves_refresh_audit_without_appearing_in_item_activity() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, SelectionAction, TableCommand,
    };

    let f = Fixture::with_titles(["First", "Second"]);
    let actor = f.seed_account("move-editor", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &actor, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'target','Next group',1,true)",
        &[&f.board],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "move-editor", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let audit_column = Uuid::new_v4();
    let text_column = Uuid::new_v4();
    let mut revision = client
        .read_column_structure(f.board)
        .unwrap()
        .board_revision;
    for (id, kind, title, position) in [
        (audit_column, ColumnKind::LastUpdated, "Last updated", 1),
        (text_column, ColumnKind::Text, "GroupId", 2),
    ] {
        revision = client
            .create_column(
                f.board,
                &CreateColumn {
                    id,
                    board_revision: revision,
                    column_revision: 0,
                    title: title.into(),
                    kind,
                    position,
                    width: 160,
                    connection_config: None,
                    preserve_text_on_connect: false,
                    button: None,
                    auto_number: None,
                    progress_tracking: None,
                    done_status_labels: None,
                    formula: None,
                    mirror: None,
                    extraction: None,
                    labels: None,
                },
            )
            .unwrap()
            .board_revision;
    }
    let written = client
        .save_cell(
            f.board,
            text_column,
            SECOND,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("Column edit".into())),
            },
        )
        .unwrap();
    let text_history = client.item_activity(f.board, SECOND).unwrap();
    assert!(
        text_history
            .iter()
            .any(|entry| entry.field == "GroupId" && entry.after == "Column edit")
    );

    let stamp = |item| {
        client
            .read_columns(f.board)
            .unwrap()
            .cells
            .into_iter()
            .find_map(|cell| {
                if cell.column_id == audit_column
                    && cell.item_id == item
                    && let CellValue::LastUpdated(stamp) = cell.value
                {
                    Some(stamp)
                } else {
                    None
                }
            })
            .unwrap()
    };
    let group_history = |db: &mut postgres::Client, item| {
        db.query(
            "SELECT before_value,after_value,revision,actor_id,actor_name,
                    to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
             FROM item_activity WHERE board_id=$1 AND item_id=$2 AND field='GroupId' AND column_id IS NULL",
            &[&f.board, &item],
        ).unwrap().into_iter().map(|row| (
            row.get::<_, String>(0), row.get::<_, String>(1), row.get::<_, i64>(2),
            row.get::<_, Uuid>(3), row.get::<_, String>(4), row.get::<_, String>(5),
        )).collect::<Vec<_>>()
    };

    let created = stamp(FIRST);
    let moved = client
        .move_main_table_item(f.board, FIRST, "target", 1)
        .unwrap();
    let direct = group_history(&mut db, FIRST);
    assert_eq!(direct.len(), 1);
    assert_eq!(
        (
            &direct[0].0[..],
            &direct[0].1[..],
            direct[0].2,
            direct[0].3,
            &direct[0].4[..]
        ),
        ("main", "target", moved.revision, actor, "move-editor")
    );
    let accepted = stamp(FIRST);
    assert_eq!(
        (&accepted.at, accepted.actor_id, &accepted.actor_name),
        (&direct[0].5, Some(actor), &direct[0].4)
    );
    assert!(accepted.at > created.at);
    assert!(client.item_activity(f.board, FIRST).unwrap().is_empty());

    let unchanged = client
        .move_main_table_item(f.board, FIRST, "target", moved.revision)
        .unwrap();
    assert_eq!(unchanged, moved);
    let selection = TableCommand::Selection {
        operation: Uuid::new_v4(),
        board_revision: client
            .read_main_table_structure(f.board)
            .unwrap()
            .revision(),
        items: vec![(FIRST, moved.revision), (SECOND, written.revision)],
        action: SelectionAction::Move("target".into()),
    };
    client.submit_table(f.board, selection.clone()).unwrap();
    let selected = group_history(&mut db, SECOND);
    assert_eq!(selected.len(), 1);
    assert_eq!(
        (
            &selected[0].0[..],
            &selected[0].1[..],
            selected[0].2,
            selected[0].3
        ),
        ("main", "target", written.revision + 1, actor)
    );
    assert_eq!(stamp(SECOND).at, selected[0].5);
    assert_eq!(stamp(FIRST), accepted);
    client.submit_table(f.board, selection).unwrap();
    assert_eq!(group_history(&mut db, FIRST), direct);
    assert_eq!(group_history(&mut db, SECOND), selected);
    assert!(client.item_activity(f.board, FIRST).unwrap().is_empty());
    assert_eq!(client.item_activity(f.board, SECOND).unwrap(), text_history);
}

/// A same-board parent move carries its direct children with it: their group
/// follows, while parent link, archived state, cells and history identity stay.
#[test]
fn same_board_parent_move_cascades_descendants_for_the_row_menu() {
    use boardcraft_client::{EditClient, EditError};

    let f = Fixture::with_titles(["Parent", "Child"]);
    let actor = f.seed_account("cascade-editor", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &actor, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'target','Next group',1,true)",
        &[&f.board],
    )
    .unwrap();
    let column = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position,state) VALUES($1,$2,'Notes','text',1,0)",
        &[&column, &f.board],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$3,state=1 WHERE board_id=$1 AND id=$2",
        &[&f.board, &SECOND, &FIRST],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision)
         VALUES($1,$2,$3,'text','Accepted child content',1)",
        &[&f.board, &column, &SECOND],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "cascade-editor", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();

    let moved = client
        .move_main_table_item(f.board, FIRST, "target", 1)
        .unwrap();
    assert_eq!(moved.revision, 2);
    let child = db
        .query_one(
            "SELECT group_id,parent_item_id,state,revision,group_revision
             FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &SECOND],
        )
        .unwrap();
    assert_eq!(child.get::<_, String>(0), "target");
    assert_eq!(child.get::<_, Uuid>(1), FIRST);
    assert_eq!(child.get::<_, i32>(2), 1);
    assert_eq!(child.get::<_, i64>(3), 2);
    assert_eq!(child.get::<_, i64>(4), 2);
    assert_eq!(
        db.query_one(
            "SELECT text_value FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&f.board, &SECOND, &column],
        )
        .unwrap()
        .get::<_, String>(0),
        "Accepted child content"
    );
    assert_eq!(
        db.query_one(
            "SELECT revision FROM item_field_revisions WHERE item_id=$1 AND field='groupId'",
            &[&SECOND],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    let history = |db: &mut postgres::Client| {
        db.query(
            "SELECT before_value,after_value,revision,actor_id FROM item_activity
             WHERE board_id=$1 AND item_id=$2 AND field='GroupId'",
            &[&f.board, &SECOND],
        )
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>(0),
                row.get::<_, String>(1),
                row.get::<_, i64>(2),
                row.get::<_, Uuid>(3),
            )
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(
        history(&mut db),
        vec![("main".into(), "target".into(), 2, actor)]
    );

    let unchanged = client
        .move_main_table_item(f.board, FIRST, "target", moved.revision)
        .unwrap();
    assert_eq!(unchanged, moved);
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &SECOND],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(history(&mut db).len(), 1);
    assert_eq!(
        client.move_main_table_item(f.board, FIRST, "target", 1),
        Err(EditError::Conflict)
    );
}

/// The selection move appends the selected roots and carries each changed
/// root's direct children in the same accepted block, so a retry cannot move or
/// bump the children twice.
#[test]
fn same_board_parent_selection_move_cascades_descendants() {
    use boardcraft_client::{EditClient, EditError, SelectionAction, TableCommand};

    let f = Fixture::with_titles(["Parent", "Child"]);
    let actor = f.seed_account("selection-cascade", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &actor, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'target','Next group',1,true)",
        &[&f.board],
    )
    .unwrap();
    let column = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position,state) VALUES($1,$2,'Notes','text',1,0)",
        &[&column, &f.board],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET parent_item_id=$3,state=1 WHERE board_id=$1 AND id=$2",
        &[&f.board, &SECOND, &FIRST],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision)
         VALUES($1,$2,$3,'text','Accepted child content',1)",
        &[&f.board, &column, &SECOND],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "selection-cascade", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();

    let command = TableCommand::Selection {
        operation: Uuid::new_v4(),
        board_revision: client
            .read_main_table_structure(f.board)
            .unwrap()
            .revision(),
        items: vec![(FIRST, 1)],
        action: SelectionAction::Move("target".into()),
    };
    client.submit_table(f.board, command.clone()).unwrap();
    let child = db
        .query_one(
            "SELECT group_id,parent_item_id,state,revision,group_revision
             FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &SECOND],
        )
        .unwrap();
    assert_eq!(child.get::<_, String>(0), "target");
    assert_eq!(child.get::<_, Uuid>(1), FIRST);
    assert_eq!(child.get::<_, i32>(2), 1);
    assert_eq!(child.get::<_, i64>(3), 2);
    assert_eq!(child.get::<_, i64>(4), 2);
    assert_eq!(
        db.query_one(
            "SELECT text_value FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&f.board, &SECOND, &column],
        )
        .unwrap()
        .get::<_, String>(0),
        "Accepted child content"
    );
    let history = db
        .query(
            "SELECT item_id,revision FROM item_activity
             WHERE board_id=$1 AND field='GroupId' ORDER BY item_id",
            &[&f.board],
        )
        .unwrap()
        .into_iter()
        .map(|row| (row.get::<_, Uuid>(0), row.get::<_, i64>(1)))
        .collect::<Vec<_>>();
    assert_eq!(history.len(), 2);
    assert!(history.contains(&(FIRST, 2)));
    assert!(history.contains(&(SECOND, 2)));

    client.submit_table(f.board, command).unwrap();
    assert_eq!(
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &SECOND],
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_activity WHERE board_id=$1 AND item_id=$2 AND field='GroupId'",
            &[&f.board, &SECOND],
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let stale = TableCommand::Selection {
        operation: Uuid::new_v4(),
        board_revision: client
            .read_main_table_structure(f.board)
            .unwrap()
            .revision(),
        items: vec![(FIRST, 1)],
        action: SelectionAction::Move("target".into()),
    };
    assert_eq!(
        client.submit_table(f.board, stale),
        Err(EditError::Conflict)
    );
}

#[test]
fn status_completion_selection_round_trips_without_changing_labels_or_cells() {
    use boardcraft_client::{CellEdit, CellValue, ColumnKind, CreateColumn, EditClient};

    let f = Fixture::with_titles(["First", "Second"]);
    let owner = f.seed_account("status-owner", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &owner, &workspace],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "status-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let column_id = client.read_column_structure(f.board).unwrap().columns[0].id;
    client
        .save_cell(
            f.board,
            column_id,
            FIRST,
            &CellEdit {
                revision: 1,
                value: CellValue::Status(Some("working".into())),
            },
        )
        .unwrap();
    let initial = client.read_columns(f.board).unwrap();
    let column = &initial.columns[0];
    assert_eq!(
        column
            .status_completion
            .iter()
            .filter(|label| label.is_done)
            .map(|label| label.key.as_str())
            .collect::<Vec<_>>(),
        ["done"]
    );
    let choices = client
        .read_status_labels(f.board, column_id)
        .unwrap()
        .choices;
    assert_eq!(
        column
            .status_completion
            .iter()
            .map(|label| (&label.key, &label.label))
            .collect::<Vec<_>>(),
        choices
            .iter()
            .map(|label| (&label.key, &label.label))
            .collect::<Vec<_>>()
    );
    let done = vec!["done".to_owned(), "working".to_owned()];
    let mut draft = CreateColumn {
        id: column_id,
        board_revision: initial.board_revision,
        column_revision: column.revision,
        title: column.title.clone(),
        kind: ColumnKind::Status,
        position: column.position,
        width: column.width,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: Some(done.clone()),
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let selected = client.create_column(f.board, &draft).unwrap();
    let mut expected = column.clone();
    expected.revision += 1;
    for label in &mut expected.status_completion {
        label.is_done = done.contains(&label.key);
    }
    assert_eq!(selected.columns, vec![expected.clone()]);
    assert_eq!(selected.cells, initial.cells);
    assert_eq!(
        client
            .read_status_labels(f.board, column_id)
            .unwrap()
            .choices,
        choices
    );
    assert_eq!(
        client
            .read_main_table_window(f.board, 0, 1)
            .unwrap()
            .columns
            .columns,
        selected.columns
    );

    draft.board_revision = selected.board_revision;
    draft.column_revision = expected.revision;
    draft.title = "Stage".into();
    draft.done_status_labels = None;
    let legacy = gql(
        host.port,
        Some(token.encoded()),
        json!({
            "query":"mutation($id:UUID!,$input:String!){saveColumn(boardId:$id,input:$input){columns{id title width revision}}}",
            "variables":{"id": f.board, "input":serde_json::to_string(&draft).unwrap()},
        }),
    );
    assert_eq!(legacy.status, 200);
    let legacy = json_body(&legacy);
    assert!(legacy["errors"].is_null(), "{legacy}");
    assert_eq!(
        payload(&legacy, "saveColumn")["columns"][0]["title"],
        "Stage"
    );

    let renamed = client.read_column_structure(f.board).unwrap();
    assert_eq!(
        renamed.columns[0].status_completion,
        expected.status_completion
    );
    draft.board_revision = renamed.board_revision;
    draft.column_revision = renamed.columns[0].revision;
    draft.done_status_labels = Some(Vec::new());
    let cleared = client.create_column(f.board, &draft).unwrap();
    assert_eq!(cleared.cells, initial.cells);
    for label in &mut expected.status_completion {
        label.is_done = false;
    }
    assert_eq!(
        cleared.columns[0].status_completion,
        expected.status_completion
    );
    assert_eq!(
        client
            .read_status_labels(f.board, column_id)
            .unwrap()
            .choices,
        choices
    );
}

#[test]
fn progress_tracking_round_trips_weights_and_bounded_derived_values() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, ColumnState, CreateColumn, EditClient, EditError,
        ProgressTrackingSettings, ProgressWeight, SetColumnState,
    };

    let f = Fixture::with_titles(["First", "Second"]);
    let owner = f.seed_account("progress-owner", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let second_status = Uuid::new_v4();
    let mut db = f.connect();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &owner, &workspace],
    )
    .unwrap();
    let first_status: Uuid = db
        .query_one(
            "SELECT id FROM board_columns WHERE board_id=$1 AND kind='status'",
            &[&f.board],
        )
        .unwrap()
        .get(0);
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Second status','status',1)",
        &[&f.board, &second_status],
    )
    .unwrap();

    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "progress-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let column_id = Uuid::new_v4();
    let mut draft = CreateColumn {
        id: column_id,
        board_revision: client
            .read_column_structure(f.board)
            .unwrap()
            .board_revision,
        column_revision: 0,
        title: "Progress tracking".into(),
        kind: ColumnKind::ProgressTracking,
        position: 2,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let weights = |a, b| {
        Some(ProgressTrackingSettings {
            sources: vec![
                ProgressWeight {
                    column_id: first_status.to_string(),
                    basis_points: a,
                },
                ProgressWeight {
                    column_id: second_status.to_string(),
                    basis_points: b,
                },
            ],
        })
    };
    let created = client.create_column(f.board, &draft).unwrap();
    let definition = created
        .columns
        .iter()
        .find(|column| column.id == column_id)
        .unwrap();
    assert_eq!(definition.progress_tracking, weights(5_000, 5_000));
    draft.board_revision = created.board_revision;
    draft.column_revision = definition.revision;
    draft.progress_tracking = weights(6_043, 3_957);
    let configured = client.create_column(f.board, &draft).unwrap();
    let first = configured
        .cells
        .iter()
        .find(|cell| cell.column_id == first_status && cell.item_id == FIRST)
        .unwrap();
    let set_done = |db: &mut postgres::Client, is_done: bool| {
        db.execute(
            "UPDATE status_labels SET is_done=$2 WHERE column_id=$1 AND key='done'",
            &[&first_status, &is_done],
        )
        .unwrap();
    };
    set_done(&mut db, false);
    client
        .save_cell(
            f.board,
            first_status,
            FIRST,
            &CellEdit {
                revision: first.revision,
                value: CellValue::Status(Some("done".into())),
            },
        )
        .unwrap();
    assert!(
        client
            .read_columns(f.board)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.column_id == column_id
                && cell.item_id == FIRST
                && cell.value == CellValue::ProgressTracking(0))
    );
    set_done(&mut db, true);

    let first_window = client.read_main_table_window(f.board, 0, 1).unwrap();
    assert_eq!(first_window.columns.columns, configured.columns);
    let progress = first_window
        .columns
        .cells
        .iter()
        .find(|cell| cell.column_id == column_id)
        .unwrap();
    assert_eq!(
        (progress.item_id, &progress.value),
        (FIRST, &CellValue::ProgressTracking(6_043))
    );
    let second_window = client.read_main_table_window(f.board, 1, 1).unwrap();
    assert!(
        second_window
            .columns
            .cells
            .iter()
            .any(|cell| cell.column_id == column_id
                && cell.item_id == SECOND
                && cell.value == CellValue::ProgressTracking(0))
    );
    assert!(
        client
            .read_columns(f.board)
            .unwrap()
            .cells
            .contains(progress)
    );
    assert_eq!(
        client.save_cell(
            f.board,
            column_id,
            FIRST,
            &CellEdit {
                revision: progress.revision,
                value: CellValue::ProgressTracking(10_000),
            }
        ),
        Err(EditError::InvalidDraft)
    );
    let hidden_source = client
        .set_column_state(
            f.board,
            first_status,
            &SetColumnState {
                board_revision: first_window.board_revision,
                state: ColumnState::Hidden,
            },
        )
        .unwrap();
    let tracker = hidden_source
        .columns
        .iter()
        .find(|column| column.id == column_id)
        .unwrap();
    assert_eq!(tracker.progress_tracking, draft.progress_tracking);
    assert!(
        hidden_source
            .cells
            .iter()
            .any(|cell| cell.column_id == column_id
                && cell.item_id == FIRST
                && cell.value == CellValue::ProgressTracking(0))
    );
}

#[test]
fn global_search_typed_operations_export_only_visible_rows() {
    let f = Fixture::with_titles(["Private amber", "Private cobalt"]);
    let owner = f.seed_account("search-owner", "password", Role::Owner);
    f.seed_account("search-member", "password", Role::Member);
    let workspace = Uuid::new_v4();
    let mut db = f.connect();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Search',0,true,true)",&[&workspace,&owner]).unwrap();
    db.execute("INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position,kind) VALUES($1,$2,$3,'Review',0,'private')",&[&f.board,&owner,&workspace]).unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let input = json!({"query":"Private","types":["ITEM"],"mode":"CLASSIC","workspaceIds":[],"boardIds":[],"personIds":[],"groupIds":[],"postFilters":[],"fileTypes":[],"includeArchived":false,"relation":"ANY","sort":"RELEVANCE","limit":1,"offset":1});
    let id = Uuid::new_v4();
    for (name, count) in [("search-owner", 2), ("search-member", 0)] {
        let token = sign_in(&f.schema.config, name, "password").unwrap();
        let run = |query: &str| {
            let result = json_body(&gql(
                host.port,
                Some(token.encoded()),
                json!({"query":query,"variables":{"input":input,"id":id}}),
            ));
            assert!(result["errors"].is_null(), "{result}");
            result["data"].clone()
        };
        let page = run(r#"query($input:GlobalSearchInput!){
            globalSearch(input:$input){
                totalCount hasMore offset issues
                results {
                    key kind title snippet href workspaceId workspaceName boardId boardName itemId itemName
                    groupId groupName postId fileId documentColumnId personId createdAt isSubitem archived
                    contentType fileSize authorId authorName postIsReply parentPostId attachmentCount
                    hasMoreAttachments attachments { id name contentType size href available }
                    personKind personRole personSource
                }
                boardTables {
                    boardId boardName
                    groups { ... on BoardGroup { id boardId name position color revision state collapsed } }
                    columns { ... on BoardColumn {
                        id boardId name kind formulaExpression formulaItemScope position width isSystem
                        legacyField defaultLabelId revision state allowMultipleConnections isImportedConnection
                        mirrorSettings { connectionColumnId numbers doneOnly targets { boardId columnId } }
                        button { text color } autoNumber { acrossBoard descending prefix }
                        progressTracking { sources { columnId percent } }
                        extraction { sourceColumnId mode instructions }
                        connectedBoardIds connectedBoards { id name workspaceName }
                        labels { isDone id name color position state }
                    } }
                    people { id name role canAssign }
                    labels { kind id name position color }
                    productColumns { id name position labels { value labelId name color position } }
                    items { ... on WorkItem {
                        mirrorCells { columnId kind numberResult doneOnly issue
                            values { itemId boardId itemName columnId text color done } }
                        timeCells { columnId completedSeconds runningSince runningId }
                        autoNumber { groupNumber groupSize boardNumber boardSize }
                        creationActor lastUpdated { at actor } id sourceId boardId parentItemId subitemCount
                        updateCount checklistTotal checklistCompleted state name groupId status category
                        priority approved assigned enteredBy recorded due completed revision createdAt
                        calculatedCells { applicable columnId numberText error }
                        connectionCells { ... on BoardConnectionCell {
                            columnId totalCount hasMore usesImportedConnections itemRevision columnRevision
                            links { itemId boardId itemName boardName url available imported sourceItemId }
                        } }
                        fileCells { columnId count } productStatuses { columnId labelId value }
                        cells { columnId docTitle text labelId labelIds people date time linkUrl linkText
                            locationAddress locationLatitude locationLongitude countryCode countryName
                            timelineStart timelineEnd checked numberText }
                    } }
                }
            }
            exportGlobalSearch(input:$input){fileName contentBase64 rows}
            searchSuggestions(query:"Private") searchWorkspaceChoices(query:"Search"){choices{id name} offset}
        }"#);
        assert_eq!(page["globalSearch"]["totalCount"], count);
        assert_eq!(page["exportGlobalSearch"]["rows"], count);
        assert!(
            page["exportGlobalSearch"]["contentBase64"]
                .as_str()
                .unwrap()
                .starts_with("UEs")
        );
        if count == 0 {
            assert_eq!(page["globalSearch"]["boardTables"], json!([]));
            assert_eq!(page["searchSuggestions"], json!([]));
            assert_eq!(
                run("{searchHome{savedSearches{id} recentSearches{id}}}")["searchHome"]["recentSearches"],
                json!([])
            );
        } else {
            let item = &page["globalSearch"]["boardTables"][0]["items"][0];
            assert_eq!(item["id"], page["globalSearch"]["results"][0]["itemId"]);
            assert_eq!(item["autoNumber"]["boardSize"], 2);
            assert!(item["lastUpdated"]["at"].is_string());
            let saved = run(
                "mutation($id:UUID!,$input:GlobalSearchInput!){saveGlobalSearch(id:$id,name:\"Review\",input:$input){id name input{query types}} rememberGlobalSearch(input:$input) setQuickSearchForToolbar(value:true)}",
            );
            assert_eq!(saved["saveGlobalSearch"]["input"]["types"], json!(["ITEM"]));
            assert_eq!(
                run(
                    "{searchHome{savedSearches{id} recentSearches{query} useQuickSearchForToolbar}}"
                )["searchHome"]["recentSearches"][0]["query"],
                "Private"
            );
        }
    }
}

#[test]
fn audit_columns_project_viewer_local_stamps_and_keep_legacy_text() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, GlobalSearchInput,
        ItemAuditStamp, SearchResultKind,
    };

    let f = Fixture::with_titles(["First", "Second"]);
    let viewer = f.seed_account("audit-owner", "password", Role::Owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Visible',0,true,false)",
        &[&workspace, &viewer],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id,workspace_id,name,position) VALUES($1,$2,$3,'Visible',0)",
        &[&f.board, &viewer, &workspace],
    )
    .unwrap();
    db.execute(
        "INSERT INTO personal_profiles(account_id,time_zone) VALUES($1,'America/Los_Angeles')",
        &[&viewer],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET created_by=$3,creation_title=title,created_at='2026-07-01 00:15:00.123456Z'
         WHERE board_id=$1 AND id=$2",
        &[&f.board, &FIRST, &viewer],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET created_at=NULL WHERE board_id=$1 AND id=$2",
        &[&f.board, &SECOND],
    )
    .unwrap();
    let former_actor = Uuid::new_v4();
    db.execute(
        "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,occurred_at,field,before_value,after_value)
         VALUES($1,$2,1,$3,'Historical editor','2026-07-01 07:01:00.654321Z','name','Old','New')",
        &[&f.board, &FIRST, &former_actor],
    )
    .unwrap();
    let host =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "audit-owner", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let creation_column = Uuid::new_v4();
    let updated_column = Uuid::new_v4();
    let mut revision = client
        .read_column_structure(f.board)
        .unwrap()
        .board_revision;
    for (id, kind, title, position) in [
        (creation_column, ColumnKind::CreationLog, "Creation log", 1),
        (updated_column, ColumnKind::LastUpdated, "Last updated", 2),
    ] {
        revision = client
            .create_column(
                f.board,
                &CreateColumn {
                    id,
                    board_revision: revision,
                    column_revision: 0,
                    title: title.into(),
                    kind,
                    position,
                    width: 160,
                    connection_config: None,
                    preserve_text_on_connect: false,
                    button: None,
                    auto_number: None,
                    progress_tracking: None,
                    done_status_labels: None,
                    formula: None,
                    mirror: None,
                    extraction: None,
                    labels: None,
                },
            )
            .unwrap()
            .board_revision;
    }
    let window = client.read_main_table_window(f.board, 0, 2).unwrap();
    let cell = |item, column| {
        window
            .columns
            .cells
            .iter()
            .find(|cell| cell.item_id == item && cell.column_id == column)
            .unwrap()
    };
    let creation = cell(FIRST, creation_column);
    assert_eq!(
        creation.value,
        CellValue::CreationLog(ItemAuditStamp {
            actor_id: Some(viewer),
            actor_name: "audit-owner".into(),
            at: "2026-07-01T00:15:00.123456Z".into(),
            local_date: "2026-06-30".into(),
            local_time: "17:15".into(),
        })
    );
    assert_eq!(
        cell(FIRST, updated_column).value,
        CellValue::LastUpdated(ItemAuditStamp {
            actor_id: Some(former_actor),
            actor_name: "Historical editor".into(),
            at: "2026-07-01T07:01:00.654321Z".into(),
            local_date: "2026-07-01".into(),
            local_time: "00:01".into(),
        })
    );
    assert_eq!(
        cell(SECOND, updated_column).value,
        CellValue::LastUpdated(ItemAuditStamp {
            actor_name: "Unknown source person".into(),
            ..Default::default()
        })
    );
    assert_eq!(
        client.save_cell(
            f.board,
            creation_column,
            FIRST,
            &CellEdit {
                revision: creation.revision,
                value: creation.value.clone(),
            }
        ),
        Err(EditError::InvalidDraft)
    );

    let search = GlobalSearchInput {
        query: "First".into(),
        types: vec![SearchResultKind::Item],
        ..Default::default()
    };
    let search_page = client.global_search(&search).unwrap();
    let search_cell = search_page.board_tables[0]
        .cells
        .iter()
        .find(|cell| cell.column_id == creation_column)
        .unwrap();
    assert_eq!(search_cell.value, creation.value);
    let old_search = gql(
        host.port,
        Some(token.encoded()),
        json!({
            "query":"query($input: String!){globalSearch:globalSearchJson(input:$input)}",
            "variables":{"input":serde_json::to_string(&search).unwrap()},
        }),
    );
    let old_search = payload(&json_body(&old_search), "globalSearch");
    let old_search: Value = serde_json::from_str(old_search.as_str().unwrap()).unwrap();
    let old_search_cell = old_search["board_tables"][0]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| cell["column_id"] == creation_column.to_string())
        .unwrap();
    assert_eq!(
        old_search_cell["value"]["value"],
        "audit-owner · 2026-06-30 17:15"
    );

    db.execute(
        "UPDATE personal_profiles SET time_zone='Invalid time zone' WHERE account_id=$1",
        &[&viewer],
    )
    .unwrap();
    let old_client = gql(
        host.port,
        Some(token.encoded()),
        json!({
            "query":"query($id: UUID!){columns(boardId:$id){cells{columnId itemId value{value{... on TextCellValue{text}}}}}}",
            "variables":{"id":f.board},
        }),
    );
    assert_eq!(old_client.status, 200);
    let old_client = json_body(&old_client);
    assert!(old_client["errors"].is_null(), "{old_client}");
    let columns = payload(&old_client, "columns");
    let old_creation = columns["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| {
            cell["columnId"] == creation_column.to_string() && cell["itemId"] == FIRST.to_string()
        })
        .unwrap();
    assert_eq!(
        old_creation["value"]["value"]["text"],
        "audit-owner · 2026-07-01 10:15"
    );
}

#[test]
fn graphql_mutation_uses_the_fixture_path_contract() {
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
            "query": "mutation($board: UUID!, $item: UUID!, $input: String!) { saveItem(boardId: $board, itemId: $item, input: $input) { id title revision } }",
            "variables": {
                "board": f.board,
                "item": FIRST,
                "input": json!({"title": "Review artwork", "revision": 1}).to_string(),
            }
        }),
    );
    assert_eq!(body.status, 200);
    let body = json_body(&body);
    assert!(
        body["errors"].is_null(),
        "unexpected GraphQL errors: {body}"
    );
    let saved = payload(&body, "saveItem");
    assert_eq!(saved["title"], "Review artwork");
    let reader = f
        .connect()
        .query_one(
            "SELECT title FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &FIRST],
        )
        .unwrap();
    assert_eq!(reader.get::<_, String>(0), "Review artwork");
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
    assert_eq!(
        introspection["data"]["__schema"]["mutationType"]["name"],
        "Mutation"
    );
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

    // The superseded JSON operation routes are gone.
    let removed = send(f.host.port, "GET", "/navigation/boards", &[], "");
    assert_eq!(removed.status, 404);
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
        assert_eq!(denied["errors"][0]["extensions"]["http"], 403);
    }

    let navigation_read = gql(
        navigation.port,
        Some(fresh.encoded()),
        json!({"query":"query($id: UUID!) { board(boardId: $id) { items { id name revision } } }","variables":{"id":f.board}}),
    );
    assert_eq!(navigation_read.status, 200);
    let navigation_read = json_body(&navigation_read);
    assert!(navigation_read["errors"].is_null());
    assert!(payload(&navigation_read, "board")["items"].is_array());

    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let cross_origin = send(
        web.port,
        "POST",
        "/web/api/graphql",
        &[
            ("Authorization", &format!("Bearer {}", fresh.encoded())),
            ("Origin", &origin),
        ],
        &json!({"query":"{ apiVersion }"}).to_string(),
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
            "query":"query BoardRead($id: UUID!) { board(boardId: $id) { groups { id name revision color collapsed } items { id name groupId revision } } }",
            "variables":{"id":f.board},
            "operationName":"BoardRead"
        })
        .to_string(),
    );
    assert_eq!(same_origin.status, 200);
    let same_origin = json_body(&same_origin);
    assert!(
        same_origin["errors"].is_null(),
        "unexpected GraphQL errors: {same_origin}"
    );
    let snapshot = payload(&same_origin, "board");
    assert_eq!(snapshot["groups"][0]["name"], "Items");
    assert_eq!(snapshot["items"][0]["name"], "Review");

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

#[test]
fn workspace_chat_transport_permissions_retry_paging_and_reload() {
    use boardcraft_client::{EditClient, EditError};
    let f = Fixture::with_titles(["Conversations", "Other"]);
    let owner = f.seed_account("chat-owner", "password", Role::Owner);
    let member = f.seed_account("chat-member", "password", Role::Member);
    let _viewer = f.seed_account("chat-viewer", "password", Role::Viewer);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    let private = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Shared chat',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Private chat',1,true,false)",
        &[&private, &owner],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "chat-owner", "password").unwrap();
    let member_token = sign_in(&f.schema.config, "chat-member", "password").unwrap();
    let viewer_token = sign_in(&f.schema.config, "chat-viewer", "password").unwrap();
    let owner_client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let member_client = EditClient::with_bearer(native.port, member_token.encoded()).unwrap();
    let viewer_client = EditClient::with_bearer(native.port, viewer_token.encoded()).unwrap();

    // Only active workspaces visible to the account are listed, ordered by position.
    let owner_dir = owner_client.workspace_chats(0, 50, String::new()).unwrap();
    assert_eq!(
        owner_dir
            .channels
            .iter()
            .map(|channel| channel.name.as_str())
            .collect::<Vec<_>>(),
        ["Shared chat", "Private chat"]
    );
    assert!(owner_dir.channels.iter().all(|channel| channel.can_send));
    assert!(!owner_dir.has_more);
    assert_eq!(owner_dir.next_skip, None);
    let viewer_dir = viewer_client.workspace_chats(0, 50, String::new()).unwrap();
    assert_eq!(viewer_dir.channels.len(), 1);
    assert_eq!(viewer_dir.channels[0].name, "Shared chat");
    assert!(!viewer_dir.channels[0].can_send);
    assert!(
        viewer_client
            .workspace_chats(0, 50, "Private".into())
            .unwrap()
            .channels
            .is_empty()
    );
    assert_eq!(
        owner_client
            .workspace_chats(0, 50, "private".into())
            .unwrap()
            .channels
            .len(),
        1
    );
    assert_eq!(
        viewer_client.workspace_chat(private, None, 50),
        Err(EditError::Missing)
    );
    assert!(owner_client.workspace_chat(workspace, None, 0).is_err());
    assert!(owner_client.workspace_chat(workspace, Some(0), 50).is_err());
    assert_eq!(
        member_client.send_workspace_chat_message(private, Uuid::new_v4(), "No access".into()),
        Err(EditError::Missing)
    );
    assert_eq!(
        host_send(&viewer_client, workspace, "Nope"),
        Err(EditError::PermissionDenied)
    );

    let first = Uuid::new_v4();
    let sent = member_client
        .send_workspace_chat_message(workspace, first, "Hello team".into())
        .unwrap();
    assert_eq!(sent.sequence, 1);
    assert_eq!(sent.author_id, member.to_string());
    assert_eq!(sent.author_name, "chat-member");
    assert_eq!(sent.text, "Hello team");
    assert_eq!(sent.deleted_at, None);
    assert!(sent.can_delete);
    let owner_detail = owner_client.workspace_chat(workspace, None, 50).unwrap();
    assert_eq!(owner_detail.messages, std::slice::from_ref(&sent));
    assert!(owner_detail.messages[0].can_delete);
    let viewer_detail = viewer_client.workspace_chat(workspace, None, 50).unwrap();
    assert!(!viewer_detail.channel.can_send);
    assert_eq!(viewer_detail.messages.len(), 1);
    assert_eq!(viewer_detail.messages[0].id, sent.id);
    assert_eq!(viewer_detail.messages[0].text, sent.text);
    assert_eq!(viewer_detail.messages[0].created_at, sent.created_at);
    assert!(!viewer_detail.messages[0].can_delete);
    assert_eq!(
        viewer_client.workspace_chat(private, None, 50),
        Err(EditError::Missing)
    );

    // Retrying the same client identity and body recovers the accepted send.
    assert_eq!(
        member_client
            .send_workspace_chat_message(workspace, first, "Hello team".into())
            .unwrap(),
        sent
    );
    assert_eq!(
        member_client.send_workspace_chat_message(workspace, first, "Changed".into()),
        Err(EditError::Conflict)
    );
    assert_eq!(
        owner_client.send_workspace_chat_message(workspace, first, "Hello team".into()),
        Err(EditError::Conflict)
    );
    let second = Uuid::new_v4();
    let second_sent = member_client
        .send_workspace_chat_message(workspace, second, "Second".into())
        .unwrap();
    assert_eq!(second_sent.sequence, 2);
    let third = Uuid::new_v4();
    let third_sent = owner_client
        .send_workspace_chat_message(workspace, third, "Owner note".into())
        .unwrap();
    assert_eq!(third_sent.sequence, 3);

    // Viewers cannot delete. A member deletes only their own; the Owner may delete another author's message.
    assert_eq!(
        viewer_client.delete_workspace_chat_message(workspace, first),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        member_client.delete_workspace_chat_message(workspace, third),
        Err(EditError::PermissionDenied)
    );
    let second_tomb = owner_client
        .delete_workspace_chat_message(workspace, second)
        .unwrap();
    assert_eq!(second_tomb.id, second);
    assert_eq!(second_tomb.text, "");
    assert!(second_tomb.deleted_at.is_some());
    assert!(!second_tomb.can_delete);
    let first_tomb = member_client
        .delete_workspace_chat_message(workspace, first)
        .unwrap();
    assert_eq!(first_tomb.text, "");
    assert!(first_tomb.deleted_at.is_some());
    assert_eq!(
        member_client
            .delete_workspace_chat_message(workspace, first)
            .unwrap(),
        first_tomb,
        "repeated deletion is idempotent"
    );
    assert_eq!(
        member_client
            .send_workspace_chat_message(workspace, first, "Hello team".into())
            .unwrap(),
        first_tomb,
        "an accepted retry must not revive a deleted send"
    );

    // More than one page: newest page is ascending with a keyset cursor; older pages use sequences, including tombstones.
    for sequence in 4..=52 {
        let message = member_client
            .send_workspace_chat_message(workspace, Uuid::new_v4(), format!("Message {sequence}"))
            .unwrap();
        assert_eq!(message.sequence, sequence);
    }
    let newest = owner_client.workspace_chat(workspace, None, 50).unwrap();
    assert_eq!(newest.messages.len(), 50);
    assert_eq!(newest.messages[0].sequence, 3);
    assert_eq!(newest.messages[49].text, "Message 52");
    assert!(newest.has_more);
    assert_eq!(newest.next_before_sequence, Some(3));
    let older = owner_client.workspace_chat(workspace, Some(3), 50).unwrap();
    assert_eq!(
        older
            .messages
            .iter()
            .map(|message| message.sequence)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert!(
        older
            .messages
            .iter()
            .all(|message| message.deleted_at.is_some() && message.text.is_empty())
    );
    assert!(!older.has_more);
    assert_eq!(older.next_before_sequence, None);
    let directory = owner_client
        .workspace_chats(0, 50, "Shared".into())
        .unwrap();
    assert_eq!(
        directory.channels[0].latest_message_text.as_deref(),
        Some("Message 52")
    );
    assert!(directory.channels[0].latest_message_at.is_some());

    // A reloaded host reads the same persisted conversation with the existing session.
    let reloaded =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let reloaded_owner = EditClient::with_bearer(reloaded.port, token.encoded()).unwrap();
    assert_eq!(
        reloaded_owner.workspace_chat(workspace, None, 50).unwrap(),
        newest
    );

    // Another account's send becomes visible through the browser GraphQL transport on the next read.
    let live_id = Uuid::new_v4();
    let live = member_client
        .send_workspace_chat_message(workspace, live_id, "After reload".into())
        .unwrap();
    assert_eq!(live.sequence, 53);
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", web.port);
    let login = send(
        web.port,
        "POST",
        "/web/api/session",
        &[("Origin", origin.as_str()), ("Boardcraft-Web", "login")],
        &json!({"identifier":"chat-viewer","password":"password"}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let fields = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie),
        ("Boardcraft-Web", binding.as_str()),
    ];
    let browser = |request: Value| {
        let reply = send(
            web.port,
            "POST",
            "/web/api/graphql",
            &fields,
            &request.to_string(),
        );
        assert_eq!(reply.status, 200);
        json_body(&reply)
    };
    let body = browser(json!({"query": format!(
        "query {{ workspaceChats {{ channels {{ workspaceId name canSend latestMessageText }} hasMore }} workspaceChat(workspaceId: \"{workspace}\", take: 1) {{ channel {{ name canSend }} messages {{ id text sequence canDelete }} hasMore nextBeforeSequence }} }}"
    )}));
    assert!(
        body["errors"].is_null(),
        "unexpected GraphQL errors: {body}"
    );
    let channels = payload(&body, "workspaceChats");
    assert_eq!(channels["channels"].as_array().unwrap().len(), 1);
    assert_eq!(channels["channels"][0]["workspaceId"], json!(workspace));
    assert_eq!(channels["channels"][0]["name"], "Shared chat");
    assert_eq!(channels["channels"][0]["canSend"], false);
    assert_eq!(channels["channels"][0]["latestMessageText"], "After reload");
    let chat = payload(&body, "workspaceChat");
    assert_eq!(chat["channel"]["name"], "Shared chat");
    assert_eq!(chat["channel"]["canSend"], false);
    assert_eq!(chat["messages"][0]["id"], json!(live_id));
    assert_eq!(chat["messages"][0]["text"], "After reload");
    assert_eq!(chat["messages"][0]["sequence"], 53);
    assert_eq!(chat["messages"][0]["canDelete"], false);
    assert_eq!(chat["hasMore"], true);
    assert_eq!(chat["nextBeforeSequence"], 53);

    // GraphQL argument defaults match the shared contract (skip=0, take=50; workspaceChat take=50).
    let defaults = browser(json!({"query": format!(
        "query {{ workspaceChats {{ channels {{ workspaceId }} hasMore nextSkip }} workspaceChat(workspaceId: \"{workspace}\") {{ messages {{ sequence }} hasMore }} }}"
    )}));
    assert!(
        defaults["errors"].is_null(),
        "unexpected GraphQL errors: {defaults}"
    );
    let default_directory = payload(&defaults, "workspaceChats");
    assert_eq!(default_directory["channels"].as_array().unwrap().len(), 1);
    assert_eq!(default_directory["hasMore"], false);
    let default_chat = payload(&defaults, "workspaceChat");
    assert_eq!(default_chat["messages"].as_array().unwrap().len(), 50);
    assert_eq!(default_chat["messages"][0]["sequence"], 4);
    assert_eq!(default_chat["messages"][49]["sequence"], 53);
    assert_eq!(default_chat["hasMore"], true);

    let denied = browser(json!({
        "query": "mutation($input: SendWorkspaceChatMessageInput!) { sendWorkspaceChatMessage(input: $input) { id } }",
        "variables": {"input": {"workspaceId": workspace, "clientMessageId": Uuid::new_v4(), "text": "Nope"}}
    }));
    assert_eq!(denied["errors"][0]["extensions"]["http"], 403);
    let denied_delete = browser(json!({
        "query": "mutation($workspaceId: UUID!, $messageId: UUID!) { deleteWorkspaceChatMessage(workspaceId: $workspaceId, messageId: $messageId) { id } }",
        "variables": {"workspaceId": workspace, "messageId": live_id}
    }));
    assert_eq!(denied_delete["errors"][0]["extensions"]["http"], 403);
    assert_eq!(
        viewer_client.delete_workspace_chat_message(workspace, live_id),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        member_client
            .workspace_chat(workspace, None, 1)
            .unwrap()
            .messages[0]
            .id,
        live_id
    );

    // Archiving the workspace removes it from the directory and refuses reads and writes.
    db.execute(
        "UPDATE workspaces SET active=false WHERE id=$1",
        &[&workspace],
    )
    .unwrap();
    assert_eq!(
        owner_client.workspace_chat(workspace, None, 50),
        Err(EditError::Missing)
    );
    assert_eq!(
        member_client.send_workspace_chat_message(workspace, Uuid::new_v4(), "Archived".into()),
        Err(EditError::Missing)
    );
    assert_eq!(
        owner_client
            .workspace_chats(0, 50, String::new())
            .unwrap()
            .channels
            .iter()
            .map(|channel| channel.name.as_str())
            .collect::<Vec<_>>(),
        ["Private chat"]
    );
}

fn host_send(
    client: &boardcraft_client::EditClient,
    workspace: Uuid,
    text: &str,
) -> Result<boardcraft_client::WorkspaceChatMessage, boardcraft_client::EditError> {
    client.send_workspace_chat_message(workspace, Uuid::new_v4(), text.into())
}

#[test]
fn main_table_rows_carry_live_root_update_counts() {
    use boardcraft_client::{ChangePost, EditClient, PostAction, SavePost, TableViewQuery};
    let f = Fixture::with_titles(["Counted", "Other"]);
    let owner = f.seed_account("badge-owner", "password", Role::Owner);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Badges',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Badges',position=0,kind='main' WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "badge-owner", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let query = TableViewQuery::default();
    let count_in_window = |window: &boardcraft_client::TableWindow, item: Uuid| {
        window
            .items
            .iter()
            .find(|row| row.id == item)
            .map(|row| row.update_count)
            .unwrap()
    };

    // Populate the accepted table cache before any posts exist.
    let initial = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(count_in_window(&initial, FIRST), 0);
    assert_eq!(count_in_window(&initial, SECOND), 0);

    let root = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: "Root update".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    let accepted = client.save_post(f.board, FIRST, &root).unwrap();
    assert_eq!(accepted.item_revision, 2);

    // The cached table row is rebuilt from the item revision and sees the root post.
    let after_root = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(count_in_window(&after_root, FIRST), 1);
    assert_eq!(count_in_window(&after_root, SECOND), 0);

    let reply = SavePost {
        id: Uuid::new_v4(),
        parent_id: Some(root.id),
        item_revision: 2,
        body: "Direct reply".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    let accepted = client.save_post(f.board, FIRST, &reply).unwrap();
    assert_eq!(accepted.item_revision, 3);
    let after_reply = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(
        count_in_window(&after_reply, FIRST),
        1,
        "replies are not root updates"
    );

    let second_root = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 3,
        body: "Second root update".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    let accepted = client.save_post(f.board, FIRST, &second_root).unwrap();
    assert_eq!(accepted.item_revision, 4);
    let after_second = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(count_in_window(&after_second, FIRST), 2);

    // Single-item/realtime, group selection, range selection and the board snapshot
    // all carry the same real count instead of dropping the row badge.
    let single = client.read_main_table_item(f.board, FIRST).unwrap();
    assert_eq!(single.update_count, 2);
    assert_eq!(single.revision, 4);
    let structure = client.read_table_structure(f.board, &query).unwrap();
    let selection = structure
        .view_groups()
        .iter()
        .filter_map(|group| {
            client
                .read_table_group_selection(f.board, &query, &group.id)
                .ok()
        })
        .find(|selection| selection.items.iter().any(|row| row.id == FIRST))
        .expect("the first row is selected by one of its view groups");
    assert_eq!(
        selection
            .items
            .iter()
            .find(|row| row.id == FIRST)
            .unwrap()
            .update_count,
        2
    );
    let range = client
        .read_table_range_selection(f.board, &query, FIRST, SECOND)
        .unwrap();
    assert_eq!(
        range
            .items
            .iter()
            .find(|row| row.id == FIRST)
            .unwrap()
            .update_count,
        2
    );
    assert_eq!(
        client
            .read_selected_board(f.board)
            .unwrap()
            .iter()
            .find(|row| row.id == FIRST)
            .unwrap()
            .update_count,
        2
    );
    let single_id = SECOND;
    assert_eq!(
        client
            .read_main_table_item(f.board, single_id)
            .unwrap()
            .update_count,
        0
    );

    let delete_root = ChangePost {
        id: root.id,
        item_revision: 4,
        action: PostAction::Delete,
        value: true,
        reaction: None,
    };
    let deleted = client.change_post(f.board, FIRST, &delete_root).unwrap();
    assert_eq!(deleted.item_revision, 5);
    let after_delete = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(
        count_in_window(&after_delete, FIRST),
        1,
        "deleted root updates are excluded"
    );
    assert_eq!(
        client
            .read_main_table_item(f.board, FIRST)
            .unwrap()
            .update_count,
        1
    );

    let delete_second = ChangePost {
        id: second_root.id,
        item_revision: 5,
        action: PostAction::Delete,
        value: true,
        reaction: None,
    };
    client.change_post(f.board, FIRST, &delete_second).unwrap();
    let final_window = client.read_table_window(f.board, &query, 0, 48).unwrap();
    assert_eq!(count_in_window(&final_window, FIRST), 0);
}

#[test]
fn bounded_conversation_reply_pages_exclude_deleted_and_validate() {
    use boardcraft_client::{
        ChangePost, EditClient, EditError, PostAction, PostAttachment, SavePost,
    };
    let f = Fixture::with_titles(["Replies", "Other"]);
    let owner = f.seed_account("reply-owner", "password", Role::Owner);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Replies',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Replies',position=0,kind='main' WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "reply-owner", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let root = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: "Root update".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    let page = client.save_post(f.board, FIRST, &root).unwrap();
    assert_eq!(page.item_revision, 2);
    assert_eq!(page.posts[0].reply_count, 0);
    let root_id = root.id;
    let mut reply_ids = Vec::new();
    {
        let mut tx = db.transaction().unwrap();
        for n in 0..206 {
            let id = Uuid::new_v4();
            store::conversations::save(
                &mut tx,
                BoardId::new(f.board).unwrap(),
                ItemId::new(FIRST).unwrap(),
                owner,
                true,
                &store::conversations::SavePost {
                    id,
                    parent_id: Some(root_id),
                    item_revision: 1,
                    body: format!("Reply {n}"),
                    body_format: "markdown".into(),
                    attachments: Vec::new(),
                },
            )
            .unwrap();
            reply_ids.push(id);
        }
        tx.commit().unwrap();
    }
    let initial = client.read_conversation(f.board, FIRST, 0).unwrap();
    assert_eq!(initial.item_revision, 208);
    let root_post = initial
        .posts
        .iter()
        .find(|post| post.id == root_id)
        .unwrap();
    assert_eq!(root_post.reply_count, 206);
    let included = initial
        .posts
        .iter()
        .filter(|post| post.parent_id == Some(root_id))
        .collect::<Vec<_>>();
    assert_eq!(
        included.len(),
        100,
        "initial page includes one bounded reply slice"
    );
    assert!(included.iter().all(|post| post.reply_count == 0));

    // Delete a reply outside the initial slice. The total count drops and the slice stays bounded.
    let deleted_id = reply_ids[150];
    let deleted = client
        .change_post(
            f.board,
            FIRST,
            &ChangePost {
                id: deleted_id,
                item_revision: 208,
                action: PostAction::Delete,
                value: true,
                reaction: None,
            },
        )
        .unwrap();
    assert_eq!(deleted.item_revision, 209);
    let expected = db
        .query(
            "SELECT id FROM item_updates WHERE board_id=$1 AND item_id=$2 AND parent_id=$3 AND NOT deleted ORDER BY created_at,id",
            &[&f.board, &FIRST, &root_id],
        )
        .unwrap()
        .into_iter()
        .map(|row| row.get::<_, Uuid>(0))
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 205);
    assert!(!expected.contains(&deleted_id));
    let after_delete = client.read_conversation(f.board, FIRST, 0).unwrap();
    assert_eq!(after_delete.item_revision, 209);
    let root_post = after_delete
        .posts
        .iter()
        .find(|post| post.id == root_id)
        .unwrap();
    assert_eq!(root_post.reply_count, 205);
    let listed = after_delete
        .posts
        .iter()
        .filter(|post| post.parent_id == Some(root_id))
        .map(|post| post.id)
        .collect::<Vec<_>>();
    assert_eq!(listed.as_slice(), &expected[..100]);
    assert!(!after_delete.posts.iter().any(|post| post.id == deleted_id));

    let first = client
        .read_conversation_replies(f.board, FIRST, root_id, 0)
        .unwrap();
    assert_eq!(
        (first.reply_count, first.offset, first.has_more),
        (205, 0, true)
    );
    assert_eq!(first.item_revision, 209);
    let ids = first.posts.iter().map(|post| post.id).collect::<Vec<_>>();
    assert_eq!(ids.as_slice(), &expected[..100]);
    assert!(
        first
            .posts
            .iter()
            .all(|post| post.parent_id == Some(root_id) && post.reply_count == 0)
    );
    let second = client
        .read_conversation_replies(f.board, FIRST, root_id, 100)
        .unwrap();
    assert_eq!(second.reply_count, 205);
    assert!(second.has_more);
    let ids = second.posts.iter().map(|post| post.id).collect::<Vec<_>>();
    assert_eq!(ids.as_slice(), &expected[100..200]);
    let last = client
        .read_conversation_replies(f.board, FIRST, root_id, 200)
        .unwrap();
    assert_eq!(last.reply_count, 205);
    assert!(!last.has_more);
    let ids = last.posts.iter().map(|post| post.id).collect::<Vec<_>>();
    assert_eq!(ids.as_slice(), &expected[200..]);
    let beyond = client
        .read_conversation_replies(f.board, FIRST, root_id, 300)
        .unwrap();
    assert!(beyond.posts.is_empty());
    assert_eq!((beyond.reply_count, beyond.has_more), (205, false));

    assert_eq!(
        client.read_conversation_replies(f.board, FIRST, root_id, 50),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        client.read_conversation_replies(f.board, FIRST, Uuid::new_v4(), 0),
        Err(EditError::Missing)
    );
    let foreign_root = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: "Foreign root".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    client.save_post(f.board, SECOND, &foreign_root).unwrap();
    assert_eq!(
        client.read_conversation_replies(f.board, FIRST, foreign_root.id, 0),
        Err(EditError::Missing)
    );
    assert_eq!(
        client.change_post(
            f.board,
            FIRST,
            &ChangePost {
                id: expected[0],
                item_revision: 208,
                action: PostAction::Delete,
                value: true,
                reaction: None,
            },
        ),
        Err(EditError::Conflict),
        "an old item revision is rejected"
    );

    // Linked navigation stays root+target for a reply target beyond the initial slice.
    let target = expected[150];
    let linked = client.read_linked_update(f.board, FIRST, target).unwrap();
    assert_eq!(linked.posts.len(), 2);
    assert_eq!(linked.posts[0].id, root_id);
    assert_eq!(linked.posts[0].reply_count, 205);
    assert_eq!(linked.posts[1].id, target);
    assert_eq!(linked.posts[1].reply_count, 0);
    let root_link = client.read_linked_update(f.board, FIRST, root_id).unwrap();
    assert_eq!(root_link.posts.len(), 1);
    assert_eq!(root_link.posts[0].reply_count, 205);

    // Reply pages hydrate reactions and rendered HTML through the ordinary post path.
    db.execute(
        "INSERT INTO item_update_reactions(post_id,account_id,kind) VALUES($1,$2,'like')",
        &[&expected[0], &owner],
    )
    .unwrap();
    let reacted = client
        .read_conversation_replies(f.board, FIRST, root_id, 0)
        .unwrap();
    let first = reacted
        .posts
        .iter()
        .find(|post| post.id == expected[0])
        .unwrap();
    assert!(
        first
            .reactions
            .iter()
            .any(|reaction| reaction.kind == "like" && reaction.count == 1 && reaction.selected)
    );
    assert!(first.html.as_deref().is_some_and(|html| !html.is_empty()));

    // A newly saved reply with an atomic attachment appears on the next page with its file.
    let attached_id = Uuid::new_v4();
    let saved = client
        .save_post(
            f.board,
            FIRST,
            &SavePost {
                id: attached_id,
                parent_id: Some(root_id),
                item_revision: 209,
                body: "With attachment".into(),
                body_format: "markdown".into(),
                attachments: vec![PostAttachment {
                    id: Uuid::new_v4(),
                    name: "reply.txt".into(),
                    content: b"reply attachment".to_vec(),
                }],
            },
        )
        .unwrap();
    assert_eq!(saved.item_revision, 210);
    let latest = client
        .read_conversation_replies(f.board, FIRST, root_id, 200)
        .unwrap();
    assert_eq!(latest.reply_count, 206);
    assert_eq!(latest.item_revision, 210);
    assert!(!latest.has_more);
    assert_eq!(latest.posts.len(), 6);
    let attached = latest
        .posts
        .iter()
        .find(|post| post.id == attached_id)
        .unwrap();
    assert_eq!(attached.files.len(), 1);
    assert_eq!(attached.files[0].name, "reply.txt");
    assert_eq!(attached.files[0].post_id, Some(attached_id));
}

#[test]
fn scheduled_update_management_list_visibility_conflicts_and_rich_publish() {
    use boardcraft_client::{
        ChangePost, EditClient, EditError, PostAction, SavePost, SchedulePostInput,
        ScheduledPostState,
    };
    let f = Fixture::with_titles(["Scheduled", "Other"]);
    let owner = f.seed_account("scheduled-owner", "password", Role::Owner);
    let _member = f.seed_account("scheduled-member", "password", Role::Member);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Scheduled',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Scheduled',position=0,kind='main' WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let owner_token = sign_in(&f.schema.config, "scheduled-owner", "password").unwrap();
    let member_token = sign_in(&f.schema.config, "scheduled-member", "password").unwrap();
    let owner_client = EditClient::with_bearer(native.port, owner_token.encoded()).unwrap();
    let member_client = EditClient::with_bearer(native.port, member_token.encoded()).unwrap();
    let future = |db: &mut postgres::Client, minutes: i32| -> String {
        db.query_one(
            "SELECT to_char((clock_timestamp() + ($1::int * interval '1 minute'))
                AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
            &[&minutes],
        )
        .unwrap()
        .get(0)
    };
    let item_revision = |db: &mut postgres::Client| -> i64 {
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &FIRST],
        )
        .unwrap()
        .get(0)
    };

    let owner1_id = Uuid::new_v4();
    let owner1_input = SchedulePostInput {
        id: owner1_id,
        parent_id: None,
        expected_revision: 1,
        html: "<p><b>Planned</b> update</p>".into(),
        format: "html".into(),
        scheduled_at: future(&mut db, 60),
        attachments: Vec::new(),
    };
    let owner1 = owner_client
        .schedule_post(f.board, FIRST, owner1_input.clone())
        .unwrap();
    assert_eq!(owner1.state, ScheduledPostState::Pending);
    assert_eq!(owner1.revision, 1);
    assert_eq!(owner1.author_id, owner);
    assert!(owner1.html.contains("<b>Planned</b>"));
    assert_eq!(owner1.body_format, "html");
    assert_eq!(owner1.parent_id, None);
    assert!(owner1.published_at.is_none());
    assert_eq!(owner1.automatic_attempts, 0);
    assert_eq!(item_revision(&mut db), 2);
    assert_eq!(
        owner_client
            .schedule_post(f.board, FIRST, owner1_input.clone())
            .unwrap(),
        owner1,
        "identical schedule identity and content replay the accepted intent"
    );
    assert_eq!(item_revision(&mut db), 2);
    let mut conflicting = owner1_input.clone();
    conflicting.html = "<p>Different</p>".into();
    assert_eq!(
        owner_client.schedule_post(f.board, FIRST, conflicting),
        Err(EditError::Conflict)
    );
    let mut past = owner1_input.clone();
    past.id = Uuid::new_v4();
    past.scheduled_at = future(&mut db, -60);
    assert_eq!(
        owner_client.schedule_post(f.board, FIRST, past),
        Err(EditError::InvalidDraft)
    );
    let mut too_far = owner1_input.clone();
    too_far.id = Uuid::new_v4();
    too_far.scheduled_at = future(&mut db, 60 * 24 * 370);
    assert_eq!(
        owner_client.schedule_post(f.board, FIRST, too_far),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(item_revision(&mut db), 2);

    let root = SavePost {
        id: Uuid::new_v4(),
        parent_id: None,
        item_revision: 2,
        body: "Root".into(),
        body_format: "markdown".into(),
        attachments: Vec::new(),
    };
    let page = owner_client.save_post(f.board, FIRST, &root).unwrap();
    assert_eq!(page.item_revision, 3);
    let owner2_input = SchedulePostInput {
        id: Uuid::new_v4(),
        parent_id: Some(root.id),
        expected_revision: 3,
        html: "<p>Reply draft</p>".into(),
        format: "html".into(),
        scheduled_at: future(&mut db, 120),
        attachments: Vec::new(),
    };
    let owner2 = owner_client
        .schedule_post(f.board, FIRST, owner2_input)
        .unwrap();
    assert_eq!(owner2.parent_id, Some(root.id));
    let member1_input = SchedulePostInput {
        id: Uuid::new_v4(),
        parent_id: None,
        expected_revision: 4,
        html: "<p>Member plan</p>".into(),
        format: "html".into(),
        scheduled_at: future(&mut db, 180),
        attachments: Vec::new(),
    };
    let member1 = member_client
        .schedule_post(f.board, FIRST, member1_input)
        .unwrap();
    assert_eq!(item_revision(&mut db), 5);

    let owner_list = owner_client
        .read_scheduled_updates(f.board, FIRST, 0)
        .unwrap();
    assert_eq!(
        owner_list
            .posts
            .iter()
            .map(|post| post.id)
            .collect::<Vec<_>>(),
        [owner1.id, owner2.id, member1.id]
    );
    assert!(!owner_list.has_more);
    let member_list = member_client
        .read_scheduled_updates(f.board, FIRST, 0)
        .unwrap();
    assert_eq!(
        member_list
            .posts
            .iter()
            .map(|post| post.id)
            .collect::<Vec<_>>(),
        [member1.id]
    );

    let edited = owner_client
        .edit_scheduled_post(
            f.board,
            FIRST,
            owner2.id,
            owner2.revision,
            "<p>Edited <b>reply</b></p>".into(),
            "html".into(),
        )
        .unwrap();
    assert_eq!(edited.revision, 2);
    assert!(edited.html.contains("Edited"));
    assert_eq!(edited.body_source, "<p>Edited <b>reply</b></p>");
    assert_eq!(edited.body_format, "html");
    assert_eq!(item_revision(&mut db), 6);
    assert_eq!(
        owner_client.edit_scheduled_post(
            f.board,
            FIRST,
            owner2.id,
            owner2.revision,
            "<p>Stale</p>".into(),
            "html".into(),
        ),
        Err(EditError::Conflict)
    );
    assert!(matches!(
        owner_client.edit_scheduled_post(
            f.board,
            FIRST,
            owner2.id,
            edited.revision,
            "<p>Bad format</p>".into(),
            "unknown".into(),
        ),
        Err(EditError::PostContent(_))
    ));

    assert_eq!(
        member_client.cancel_scheduled_post(f.board, FIRST, member1.id, 99),
        Err(EditError::Conflict)
    );
    assert_eq!(
        member_client.cancel_scheduled_post(f.board, FIRST, owner1.id, owner1.revision),
        Err(EditError::PermissionDenied)
    );
    let cancelled = member_client
        .cancel_scheduled_post(f.board, FIRST, member1.id, member1.revision)
        .unwrap();
    assert_eq!(cancelled.state, ScheduledPostState::Cancelled);
    assert_eq!(cancelled.html, "");
    assert_eq!(cancelled.body_source, "");
    assert_eq!(cancelled.error, None);
    assert_eq!(cancelled.next_attempt_at, None);
    assert_eq!(cancelled.revision, 2);
    assert_eq!(item_revision(&mut db), 7);
    assert_eq!(
        member_client
            .cancel_scheduled_post(f.board, FIRST, member1.id, member1.revision)
            .unwrap(),
        cancelled,
        "repeated cancellation is idempotent even with an older revision"
    );
    assert_eq!(item_revision(&mut db), 7);
    assert_eq!(
        owner_client.edit_scheduled_post(
            f.board,
            FIRST,
            member1.id,
            cancelled.revision,
            "<p>No</p>".into(),
            "html".into(),
        ),
        Err(EditError::Conflict)
    );
    assert_eq!(
        owner_client.publish_scheduled_post(f.board, FIRST, member1.id, cancelled.revision),
        Err(EditError::Conflict)
    );
    assert_eq!(
        owner_client.retry_scheduled_post(
            f.board,
            FIRST,
            member1.id,
            cancelled.revision,
            future(&mut db, 240),
        ),
        Err(EditError::Conflict)
    );
    assert_eq!(
        member_client
            .read_scheduled_updates(f.board, FIRST, 0)
            .unwrap()
            .posts
            .len(),
        0,
        "cancelled rows leave the pending/failed list"
    );

    let past_retry = future(&mut db, -5);
    assert_eq!(
        owner_client.retry_scheduled_post(f.board, FIRST, owner2.id, edited.revision, past_retry,),
        Err(EditError::InvalidDraft)
    );
    let retry_time = future(&mut db, 300);
    let retried = owner_client
        .retry_scheduled_post(
            f.board,
            FIRST,
            owner2.id,
            edited.revision,
            retry_time.clone(),
        )
        .unwrap();
    assert_eq!(retried.state, ScheduledPostState::Pending);
    assert_eq!(retried.scheduled_at, retry_time);
    assert_eq!(
        retried.next_attempt_at.as_deref(),
        Some(retry_time.as_str())
    );
    assert_eq!(retried.automatic_attempts, 0);
    assert_eq!(retried.error, None);
    assert_eq!(retried.revision, 3);
    assert_eq!(item_revision(&mut db), 8);
    assert_eq!(
        owner_client.retry_scheduled_post(
            f.board,
            FIRST,
            owner2.id,
            edited.revision,
            future(&mut db, 360),
        ),
        Err(EditError::Conflict)
    );

    // Deleting the replied-to root invalidates rescheduling its pending reply.
    let deleted_root = owner_client
        .change_post(
            f.board,
            FIRST,
            &ChangePost {
                id: root.id,
                item_revision: 8,
                action: PostAction::Delete,
                value: true,
                reaction: None,
            },
        )
        .unwrap();
    assert_eq!(deleted_root.item_revision, 9);
    assert_eq!(
        owner_client.retry_scheduled_post(
            f.board,
            FIRST,
            owner2.id,
            retried.revision,
            future(&mut db, 420),
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(item_revision(&mut db), 9);

    // Publish now: rich source/rendered HTML publish through the real item update and keep the returned state.
    let published = owner_client
        .publish_scheduled_post(f.board, FIRST, owner1.id, owner1.revision)
        .unwrap();
    assert_eq!(published.state, ScheduledPostState::Published);
    assert_eq!(published.revision, 3);
    assert!(published.published_at.is_some());
    assert_eq!(published.error, None);
    assert_eq!(item_revision(&mut db), 10);
    let conversation = owner_client.read_conversation(f.board, FIRST, 0).unwrap();
    let live_post = conversation
        .posts
        .iter()
        .find(|post| post.id == owner1.id)
        .expect("publish now creates the item update");
    assert!(
        live_post
            .html
            .as_deref()
            .is_some_and(|html| html.contains("Planned"))
    );
    assert!(live_post.body.contains("Planned"));
    assert_eq!(
        owner_client
            .publish_scheduled_post(f.board, FIRST, owner1.id, 999)
            .unwrap(),
        published,
        "publishing an already-published row is an idempotent return"
    );
    assert_eq!(item_revision(&mut db), 10);
    assert_eq!(
        owner_client.cancel_scheduled_post(f.board, FIRST, owner1.id, published.revision),
        Err(EditError::Conflict)
    );
    assert_eq!(
        member_client.publish_scheduled_post(f.board, FIRST, owner1.id, published.revision),
        Err(EditError::PermissionDenied)
    );
    let owner_after_publish = owner_client
        .read_scheduled_updates(f.board, FIRST, 0)
        .unwrap();
    assert_eq!(
        owner_after_publish
            .posts
            .iter()
            .map(|post| post.id)
            .collect::<Vec<_>>(),
        [owner2.id]
    );

    // Bulk pending/failed rows exercise the 50-row page and owner/member visibility.
    let mut bulk = Vec::new();
    for n in 0..52 {
        let id = Uuid::new_v4();
        let when: String = db
            .query_one(
                "SELECT to_char((clock_timestamp() + (($1::int) * interval '1 minute'))
                    AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
                &[&(500 + n)],
            )
            .unwrap()
            .get(0);
        db.execute(
            "INSERT INTO scheduled_updates(
                id,board_id,item_id,author_id,body,body_source,body_format,scheduled_at,state,next_attempt_at)
             VALUES($1,$2,$3,$4,$5,$5,'markdown',$6::text::timestamptz,'pending',$6::text::timestamptz)",
            &[&id, &f.board, &FIRST, &owner, &format!("Bulk {n}"), &when],
        )
        .unwrap();
        bulk.push(id);
    }
    let failed_id = bulk[0];
    db.execute(
        "UPDATE scheduled_updates
         SET state='failed',error='Publishing failed',automatic_attempts=2,next_attempt_at=NULL
         WHERE id=$1",
        &[&failed_id],
    )
    .unwrap();
    let first_page = owner_client
        .read_scheduled_updates(f.board, FIRST, 0)
        .unwrap();
    assert_eq!(first_page.posts.len(), 50);
    assert!(first_page.has_more);
    let expected_ids: Vec<Uuid> = db
        .query(
            "SELECT id FROM scheduled_updates
             WHERE board_id=$1 AND item_id=$2 AND author_id=$3
               AND state IN ('pending','failed')
             ORDER BY scheduled_at,id",
            &[&f.board, &FIRST, &owner],
        )
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        first_page
            .posts
            .iter()
            .map(|post| post.id)
            .collect::<Vec<_>>(),
        expected_ids[..50]
    );
    let failed = first_page
        .posts
        .iter()
        .find(|post| post.id == failed_id)
        .unwrap();
    assert_eq!(failed.state, ScheduledPostState::Failed);
    assert_eq!(failed.error.as_deref(), Some("Publishing failed"));
    assert_eq!(failed.automatic_attempts, 2);
    let second_page = owner_client
        .read_scheduled_updates(f.board, FIRST, 50)
        .unwrap();
    assert_eq!(
        second_page
            .posts
            .iter()
            .map(|post| post.id)
            .collect::<Vec<_>>(),
        expected_ids[50..]
    );
    assert!(!second_page.has_more);
    let beyond = owner_client
        .read_scheduled_updates(f.board, FIRST, 100)
        .unwrap();
    assert!(beyond.posts.is_empty());
    assert!(!beyond.has_more);
    assert_eq!(
        owner_client.read_scheduled_updates(f.board, FIRST, 100_001),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        member_client
            .read_scheduled_updates(f.board, FIRST, 0)
            .unwrap()
            .posts
            .len(),
        0
    );
    let failed_revision = failed.revision;
    let retried_failed = owner_client
        .retry_scheduled_post(
            f.board,
            FIRST,
            failed_id,
            failed_revision,
            future(&mut db, 700),
        )
        .unwrap();
    assert_eq!(retried_failed.state, ScheduledPostState::Pending);
    assert_eq!(retried_failed.automatic_attempts, 0);
    assert_eq!(retried_failed.error, None);
    assert_eq!(retried_failed.revision, failed_revision + 1);

    let pending_bulk = bulk[1];
    assert_eq!(
        owner_client.publish_scheduled_post(f.board, FIRST, pending_bulk, 999),
        Err(EditError::Conflict)
    );
    assert_eq!(
        member_client.publish_scheduled_post(f.board, FIRST, pending_bulk, 1),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn scheduled_attachment_survives_edit_retry_and_publishes_real_file() {
    use boardcraft_client::{
        EditClient, EditError, PostAttachment, SchedulePostInput, ScheduledPostState,
    };
    let f = Fixture::with_titles(["Attached", "Other"]);
    let owner = f.seed_account("attached-owner", "password", Role::Owner);
    f.seed_account("attached-reader", "password", Role::Member);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Attached',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Attached',position=0,kind='main' WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let token = sign_in(&f.schema.config, "attached-owner", "password").unwrap();
    let client = EditClient::with_bearer(native.port, token.encoded()).unwrap();
    let reader_token = sign_in(&f.schema.config, "attached-reader", "password").unwrap();
    let reader = EditClient::with_bearer(native.port, reader_token.encoded()).unwrap();
    let future = |db: &mut postgres::Client, minutes: i32| -> String {
        db.query_one(
            "SELECT to_char((clock_timestamp() + ($1::int * interval '1 minute'))
                AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
            &[&minutes],
        )
        .unwrap()
        .get(0)
    };
    let item_revision = |db: &mut postgres::Client| -> i64 {
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &FIRST],
        )
        .unwrap()
        .get(0)
    };

    let photo_id = Uuid::new_v4();
    let photo_bytes = b"\x89PNG\r\n\x1a\nscheduled-png-preview".to_vec();
    let photo = PostAttachment {
        id: photo_id,
        name: "photo.png".into(),
        content: photo_bytes.clone(),
    };
    let first_input = SchedulePostInput {
        id: Uuid::new_v4(),
        parent_id: None,
        expected_revision: 1,
        html: "<p>Attached <b>photo</b></p>".into(),
        format: "html".into(),
        scheduled_at: future(&mut db, 90),
        attachments: vec![photo.clone()],
    };
    let first = client
        .schedule_post(f.board, FIRST, first_input.clone())
        .unwrap();
    assert_eq!(first.state, ScheduledPostState::Pending);
    assert_eq!(item_revision(&mut db), 2);
    assert_eq!(first.files.len(), 1);
    assert_eq!(first.files[0].id, photo_id);
    assert_eq!(first.files[0].name, "photo.png");
    assert_eq!(first.files[0].size, photo_bytes.len() as u64);
    assert_eq!(first.files[0].content_type, "image/png");
    assert_eq!(first.files[0].owner_id, owner);
    assert_eq!(first.files[0].post_id, Some(first.id));
    assert_eq!(
        client.read_item_file(f.board, FIRST, photo_id).unwrap(),
        photo_bytes
    );
    assert!(client.read_item_file(f.board, SECOND, photo_id).is_err());
    reader.read_item_files(f.board, FIRST, 0).unwrap();
    assert!(reader.read_item_file(f.board, FIRST, photo_id).is_err());
    let marker = format!("data-reference-attachment=\"{photo_id}\"");
    assert!(first.html.contains(&marker));
    assert!(first.body_source.contains(&marker));
    assert!(
        client
            .read_item_files(f.board, FIRST, 0)
            .unwrap()
            .files
            .iter()
            .all(|file| file.id != photo_id),
        "an unpublished scheduled attachment stays out of the item gallery"
    );
    assert_eq!(
        client.schedule_post(f.board, FIRST, first_input).unwrap(),
        first,
        "replaying the same scheduled attachment is idempotent"
    );
    assert_eq!(item_revision(&mut db), 2);
    let duplicate_input = SchedulePostInput {
        id: Uuid::new_v4(),
        parent_id: None,
        expected_revision: 2,
        html: "<p>Two files</p>".into(),
        format: "html".into(),
        scheduled_at: future(&mut db, 91),
        attachments: vec![
            photo.clone(),
            PostAttachment {
                id: Uuid::new_v4(),
                name: "second.txt".into(),
                content: b"second".to_vec(),
            },
        ],
    };
    assert_eq!(
        client.schedule_post(f.board, FIRST, duplicate_input.clone()),
        Err(EditError::InvalidDraft),
        "only one attachment is supported"
    );
    // Editing the source without re-sending the marker preserves the staged attachment.
    let edited = client
        .edit_scheduled_post(
            f.board,
            FIRST,
            first.id,
            first.revision,
            "<p>Edited photo</p>".into(),
            "html".into(),
        )
        .unwrap();
    assert_eq!(edited.revision, 2);
    assert!(edited.html.contains("Edited"));
    assert!(edited.html.contains(&marker));
    assert!(edited.body_source.contains(&marker));
    assert_eq!(edited.files.len(), 1);
    assert_eq!(edited.files[0].id, photo_id);
    assert_eq!(item_revision(&mut db), 3);
    assert_eq!(
        client.edit_scheduled_post(
            f.board,
            FIRST,
            first.id,
            first.revision,
            "<p>Stale edit</p>".into(),
            "html".into(),
        ),
        Err(EditError::Conflict)
    );
    assert_eq!(item_revision(&mut db), 3);

    let published = client
        .publish_scheduled_post(f.board, FIRST, first.id, edited.revision)
        .unwrap();
    assert_eq!(published.state, ScheduledPostState::Published);
    assert_eq!(published.revision, 4);
    assert_eq!(item_revision(&mut db), 4);
    assert_eq!(published.files.len(), 1);
    assert_eq!(published.files[0].id, photo_id);
    assert_eq!(
        reader.read_item_file(f.board, FIRST, photo_id).unwrap(),
        photo_bytes
    );
    assert_eq!(
        client.read_item_file(f.board, FIRST, photo_id).unwrap(),
        photo_bytes,
        "the published attachment keeps its exact bytes for preview/download"
    );
    let gallery = client.read_item_files(f.board, FIRST, 0).unwrap();
    let gallery_file = gallery
        .files
        .iter()
        .find(|file| file.id == photo_id)
        .expect("published attachment is an item file");
    assert_eq!(gallery_file.post_id, Some(first.id));
    assert_eq!(gallery_file.name, "photo.png");
    let conversation = client.read_conversation(f.board, FIRST, 0).unwrap();
    let post = conversation
        .posts
        .iter()
        .find(|post| post.id == first.id)
        .unwrap();
    assert!(
        post.html
            .as_deref()
            .is_some_and(|html| { html.contains("Edited") && html.contains(&marker) })
    );
    assert_eq!(post.files.len(), 1);
    assert_eq!(post.files[0].id, photo_id);
    assert_eq!(post.files[0].post_id, Some(first.id));
    assert_eq!(
        client
            .publish_scheduled_post(f.board, FIRST, first.id, 999)
            .unwrap(),
        published,
        "publishing an already-published attachment row does not bump revision again"
    );
    assert_eq!(item_revision(&mut db), 4);

    // Failed retry keeps the staged bytes until publication.
    let notes_id = Uuid::new_v4();
    let notes_bytes = b"second scheduled attachment bytes".to_vec();
    let second = client
        .schedule_post(
            f.board,
            FIRST,
            SchedulePostInput {
                id: Uuid::new_v4(),
                parent_id: None,
                expected_revision: 4,
                html: "<p>Notes file</p>".into(),
                format: "html".into(),
                scheduled_at: future(&mut db, 100),
                attachments: vec![PostAttachment {
                    id: notes_id,
                    name: "notes.txt".into(),
                    content: notes_bytes.clone(),
                }],
            },
        )
        .unwrap();
    assert_eq!(second.files.len(), 1);
    assert_eq!(second.files[0].content_type, "application/octet-stream");
    assert_eq!(item_revision(&mut db), 5);
    db.execute(
        "UPDATE scheduled_updates
         SET state='failed',error='Temporary failure',automatic_attempts=1,
             next_attempt_at=NULL,attempts=1
         WHERE id=$1",
        &[&second.id],
    )
    .unwrap();
    let failed = client
        .read_scheduled_updates(f.board, FIRST, 0)
        .unwrap()
        .posts
        .into_iter()
        .find(|post| post.id == second.id)
        .unwrap();
    assert_eq!(failed.state, ScheduledPostState::Failed);
    assert_eq!(failed.files.len(), 1);
    let retry_time = future(&mut db, 200);
    let retried = client
        .retry_scheduled_post(
            f.board,
            FIRST,
            second.id,
            failed.revision,
            retry_time.clone(),
        )
        .unwrap();
    assert_eq!(retried.state, ScheduledPostState::Pending);
    assert_eq!(retried.scheduled_at, retry_time);
    assert_eq!(retried.automatic_attempts, 0);
    assert_eq!(retried.error, None);
    assert_eq!(retried.revision, failed.revision + 1);
    assert_eq!(retried.files.len(), 1);
    assert_eq!(retried.files[0].id, notes_id);
    assert_eq!(item_revision(&mut db), 6);
    let second_published = client
        .publish_scheduled_post(f.board, FIRST, second.id, retried.revision)
        .unwrap();
    assert_eq!(second_published.state, ScheduledPostState::Published);
    assert_eq!(item_revision(&mut db), 7);
    assert_eq!(
        client.read_item_file(f.board, FIRST, notes_id).unwrap(),
        notes_bytes
    );
    let conversation = client.read_conversation(f.board, FIRST, 0).unwrap();
    let second_post = conversation
        .posts
        .iter()
        .find(|post| post.id == second.id)
        .unwrap();
    assert_eq!(second_post.files.len(), 1);
    assert_eq!(second_post.files[0].name, "notes.txt");

    // Cancel clears the staged bytes and leaves the item revision bumped exactly once.
    let cancelled_file = Uuid::new_v4();
    let third = client
        .schedule_post(
            f.board,
            FIRST,
            SchedulePostInput {
                id: Uuid::new_v4(),
                parent_id: None,
                expected_revision: 7,
                html: "<p>Cancelled file</p>".into(),
                format: "html".into(),
                scheduled_at: future(&mut db, 300),
                attachments: vec![PostAttachment {
                    id: cancelled_file,
                    name: "cancel.txt".into(),
                    content: b"cancel me".to_vec(),
                }],
            },
        )
        .unwrap();
    assert_eq!(item_revision(&mut db), 8);
    assert_eq!(
        client
            .read_item_file(f.board, FIRST, cancelled_file)
            .unwrap(),
        b"cancel me"
    );
    let cancelled = client
        .cancel_scheduled_post(f.board, FIRST, third.id, third.revision)
        .unwrap();
    assert_eq!(cancelled.state, ScheduledPostState::Cancelled);
    assert!(
        client
            .read_item_file(f.board, FIRST, cancelled_file)
            .is_err()
    );
    assert_eq!(item_revision(&mut db), 9);
    let content_cleared: bool = db
        .query_one(
            "SELECT file_content IS NULL FROM scheduled_updates WHERE id=$1",
            &[&third.id],
        )
        .unwrap()
        .get(0);
    assert!(content_cleared);
    let still_unpublished: bool = db
        .query_one(
            "SELECT NOT EXISTS(SELECT 1 FROM column_files WHERE id=$1)",
            &[&cancelled_file],
        )
        .unwrap()
        .get(0);
    assert!(still_unpublished);
    assert_eq!(
        client
            .cancel_scheduled_post(f.board, FIRST, third.id, third.revision)
            .unwrap(),
        cancelled
    );
    assert_eq!(item_revision(&mut db), 9);
}

#[test]
fn scheduled_publish_reuses_conversation_side_effects_and_current_mentions() {
    use boardcraft_board::automation;
    use boardcraft_client::{
        EditClient, PostAttachment, SavePost, SchedulePostInput, ScheduledPostState,
    };
    let f = Fixture::with_titles(["Side effects", "Side effects"]);
    let owner = f.seed_account("effects-owner", "password", Role::Owner);
    let peer = f.seed_account("effects-peer", "password", Role::Member);
    f.set_creator(owner);
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Effects',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$2,name='Effects',position=0,kind='main' WHERE board_id=$1",
        &[&f.board, &workspace],
    )
    .unwrap();
    let mut rules = db.transaction().unwrap();
    for (kind, name, title, message) in [
        (
            automation::TriggerKind::PersonMentioned,
            "Mention side effect",
            "You were mentioned",
            "You were mentioned in a local item update or reply.",
        ),
        (
            automation::TriggerKind::UpdatePosted,
            "Update side effect",
            "Posted",
            "A new update",
        ),
        (
            automation::TriggerKind::ReplyPosted,
            "Reply side effect",
            "Replied",
            "A new reply",
        ),
    ] {
        let input = automation::SaveInput {
            id: format!("custom-{}", Uuid::new_v4().simple()),
            expected_revision: 0,
            name: name.into(),
            enabled: true,
            definition: automation::Definition {
                trigger: automation::Trigger {
                    kind,
                    column_id: None,
                    value: None,
                    previous_value: None,
                },
                conditions: Vec::new(),
                conditions_mode: automation::ConditionMode::All,
                action_groups: Vec::new(),
                actions: vec![automation::Action {
                    kind: automation::ActionKind::Notify,
                    column_id: None,
                    value: None,
                    person_ids: vec![if matches!(
                        kind,
                        automation::TriggerKind::PersonMentioned
                            | automation::TriggerKind::UpdatePosted
                    ) {
                        peer.to_string()
                    } else {
                        owner.to_string()
                    }],
                    days: 0,
                    recipient: Some(if kind == automation::TriggerKind::PersonMentioned {
                        automation::Recipient::TriggerPeople
                    } else {
                        automation::Recipient::People
                    }),
                    title: Some(title.into()),
                    message: Some(message.into()),
                    date_basis: None,
                }],
            },
        };
        automation::save(&mut rules, f.board, &input, owner).unwrap();
    }
    rules.commit().unwrap();
    let future = |db: &mut postgres::Client, minutes: i32| -> String {
        db.query_one(
            "SELECT to_char((clock_timestamp() + ($1::int * interval '1 minute'))
                AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
            &[&minutes],
        )
        .unwrap()
        .get(0)
    };
    let item_revision = |db: &mut postgres::Client, item: Uuid| -> i64 {
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&f.board, &item],
        )
        .unwrap()
        .get(0)
    };
    let native =
        Host::start_with_navigation(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let owner_token = sign_in(&f.schema.config, "effects-owner", "password").unwrap();
    let owner_client = EditClient::with_bearer(native.port, owner_token.encoded()).unwrap();
    let mention = |id: Uuid, label: &str| {
        format!("<span data-type=\"mention\" data-id=\"{id}\">@{label}</span>")
    };
    let root_id = Uuid::new_v4();
    let root_attachment = Uuid::new_v4();
    let scheduled_root = owner_client
        .schedule_post(
            f.board,
            FIRST,
            SchedulePostInput {
                id: root_id,
                parent_id: None,
                expected_revision: 1,
                html: format!("<p>Scheduled root {}</p>", mention(peer, "effects-peer")),
                format: "html".into(),
                scheduled_at: future(&mut db, 60),
                attachments: vec![PostAttachment {
                    id: root_attachment,
                    name: "root.txt".into(),
                    content: b"scheduled root attachment".to_vec(),
                }],
            },
        )
        .unwrap();
    assert_eq!(scheduled_root.files.len(), 1);
    assert_eq!(item_revision(&mut db, FIRST), 2);
    db.execute(
        "UPDATE accounts SET username='effects-peer-renamed' WHERE id=$1",
        &[&peer],
    )
    .unwrap();
    let normal_root_id = Uuid::new_v4();
    let normal_root_attachment = Uuid::new_v4();
    let normal_root = owner_client
        .save_post(
            f.board,
            SECOND,
            &SavePost {
                id: normal_root_id,
                parent_id: None,
                item_revision: 1,
                body: format!("<p>Scheduled root {}</p>", mention(peer, "effects-peer")),
                body_format: "html".into(),
                attachments: vec![PostAttachment {
                    id: normal_root_attachment,
                    name: "root.txt".into(),
                    content: b"scheduled root attachment".to_vec(),
                }],
            },
        )
        .unwrap();
    assert_eq!(normal_root.item_revision, 2);
    let published_root = owner_client
        .publish_scheduled_post(f.board, FIRST, root_id, scheduled_root.revision)
        .unwrap();
    assert_eq!(published_root.state, ScheduledPostState::Published);
    assert_eq!(item_revision(&mut db, FIRST), 3);
    let scheduled_page = owner_client.read_conversation(f.board, FIRST, 0).unwrap();
    let scheduled_root_post = scheduled_page
        .posts
        .iter()
        .find(|post| post.id == root_id)
        .unwrap();
    let normal_page = owner_client.read_conversation(f.board, SECOND, 0).unwrap();
    let normal_root_post = normal_page
        .posts
        .iter()
        .find(|post| post.id == normal_root_id)
        .unwrap();
    let scheduled_html = scheduled_root_post.html.as_deref().unwrap();
    assert!(
        scheduled_html.contains("@effects-peer-renamed"),
        "historical source is re-rendered with the current mention name: {scheduled_html}"
    );
    // The two items own distinct file records. Require each rendered link to
    // point at its own file before comparing the rest of the markup verbatim.
    let normalized = |html: &str, file: Uuid| {
        let marker = format!("data-reference-attachment=\"{file}\"");
        assert_eq!(html.matches(&marker).count(), 1, "{html}");
        html.replace(&marker, "data-reference-attachment=\"file\"")
    };
    assert_eq!(
        normalized(scheduled_html, root_attachment),
        normalized(
            normal_root_post.html.as_deref().unwrap(),
            normal_root_attachment
        )
    );

    let peer_token = sign_in(&f.schema.config, "effects-peer-renamed", "password").unwrap();
    let peer_client = EditClient::with_bearer(native.port, peer_token.encoded()).unwrap();
    let reply_attachment = Uuid::new_v4();
    let normal_reply_attachment = Uuid::new_v4();
    let scheduled_reply_id = Uuid::new_v4();
    let reply_input = SchedulePostInput {
        id: scheduled_reply_id,
        parent_id: Some(root_id),
        expected_revision: item_revision(&mut db, FIRST),
        html: format!("<p>Scheduled reply {}</p>", mention(owner, "effects-owner")),
        format: "html".into(),
        scheduled_at: future(&mut db, 70),
        attachments: vec![PostAttachment {
            id: reply_attachment,
            name: "reply.txt".into(),
            content: b"scheduled reply attachment".to_vec(),
        }],
    };
    let scheduled_reply = peer_client
        .schedule_post(f.board, FIRST, reply_input)
        .unwrap();
    let published_reply = peer_client
        .publish_scheduled_post(f.board, FIRST, scheduled_reply_id, scheduled_reply.revision)
        .unwrap();
    assert_eq!(published_reply.state, ScheduledPostState::Published);
    let normal_reply_id = Uuid::new_v4();
    peer_client
        .save_post(
            f.board,
            SECOND,
            &SavePost {
                id: normal_reply_id,
                parent_id: Some(normal_root_id),
                item_revision: 2,
                body: format!("<p>Scheduled reply {}</p>", mention(owner, "effects-owner")),
                body_format: "html".into(),
                attachments: vec![PostAttachment {
                    id: normal_reply_attachment,
                    name: "reply.txt".into(),
                    content: b"scheduled reply attachment".to_vec(),
                }],
            },
        )
        .unwrap();
    let scheduled_page = owner_client.read_conversation(f.board, FIRST, 0).unwrap();
    let normal_page = owner_client.read_conversation(f.board, SECOND, 0).unwrap();
    let scheduled_reply_post = scheduled_page
        .posts
        .iter()
        .find(|post| post.id == scheduled_reply_id)
        .unwrap();
    let normal_reply_post = normal_page
        .posts
        .iter()
        .find(|post| post.id == normal_reply_id)
        .unwrap();
    assert_eq!(
        normalized(
            scheduled_reply_post.html.as_deref().unwrap(),
            reply_attachment
        ),
        normalized(
            normal_reply_post.html.as_deref().unwrap(),
            normal_reply_attachment
        ),
        "scheduled replies render like normally saved replies"
    );

    let notification_counts = |db: &mut postgres::Client, item: Uuid| {
        db.query(
            "SELECT kind,title,message,recipient_id,count(*)::bigint
             FROM notification_deliveries WHERE item_id=$1
             GROUP BY kind,title,message,recipient_id
             ORDER BY kind,title,message,recipient_id",
            &[&item],
        )
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>(0),
                row.get::<_, String>(1),
                row.get::<_, String>(2),
                row.get::<_, Uuid>(3),
                row.get::<_, i64>(4),
            )
        })
        .collect::<Vec<_>>()
    };
    let run_counts = |db: &mut postgres::Client, item: Uuid| {
        db.query(
            "SELECT rule_name,outcome,count(*)::bigint
             FROM automation_runs WHERE item_id=$1
             GROUP BY rule_name,outcome
             ORDER BY rule_name,outcome",
            &[&item],
        )
        .unwrap()
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>(0),
                row.get::<_, String>(1),
                row.get::<_, i64>(2),
            )
        })
        .collect::<Vec<_>>()
    };
    let scheduled_notifications = notification_counts(&mut db, FIRST);
    let normal_notifications = notification_counts(&mut db, SECOND);
    assert_eq!(
        scheduled_notifications, normal_notifications,
        "scheduled root/reply notifications match normally saved equivalents"
    );
    assert!(
        scheduled_notifications
            .iter()
            .any(|(kind, title, _, recipient, count)| {
                kind == "mention"
                    && title == "You were mentioned"
                    && *recipient == peer
                    && *count == 1
            }),
        "root mention notification is delivered once: {scheduled_notifications:?}"
    );
    assert!(
        scheduled_notifications
            .iter()
            .any(|(kind, title, _, recipient, count)| {
                kind == "reply" && title == "New reply" && *recipient == owner && *count == 1
            }),
        "reply notification is delivered once: {scheduled_notifications:?}"
    );
    let scheduled_runs = run_counts(&mut db, FIRST);
    let normal_runs = run_counts(&mut db, SECOND);
    assert_eq!(
        scheduled_runs, normal_runs,
        "conversation automation runs match normally saved equivalents"
    );
    assert!(scheduled_runs.iter().all(|(_, _, count)| *count >= 1));
    assert!(
        scheduled_runs
            .iter()
            .any(|(name, outcome, _)| name == "Update side effect" && outcome == "succeeded")
    );
    assert!(
        scheduled_runs
            .iter()
            .any(|(name, outcome, _)| name == "Reply side effect" && outcome == "succeeded")
    );
    assert!(
        scheduled_runs
            .iter()
            .any(|(name, outcome, _)| name == "Mention side effect" && outcome == "succeeded")
    );
    let file_count = |db: &mut postgres::Client, item: Uuid| -> i64 {
        db.query_one(
            "SELECT count(*) FROM column_files WHERE item_id=$1 AND NOT deleted",
            &[&item],
        )
        .unwrap()
        .get(0)
    };
    assert_eq!(file_count(&mut db, FIRST), 2);
    assert_eq!(file_count(&mut db, SECOND), 2);

    let before_replay = (
        notification_counts(&mut db, FIRST),
        run_counts(&mut db, FIRST),
        file_count(&mut db, FIRST),
        owner_client
            .read_conversation(f.board, FIRST, 0)
            .unwrap()
            .posts
            .len(),
    );
    let replayed = owner_client
        .publish_scheduled_post(f.board, FIRST, root_id, 99)
        .unwrap();
    assert_eq!(replayed.state, ScheduledPostState::Published);
    let peer_replay = peer_client
        .publish_scheduled_post(f.board, FIRST, scheduled_reply_id, 99)
        .unwrap();
    assert_eq!(peer_replay.state, ScheduledPostState::Published);
    let after_replay = (
        notification_counts(&mut db, FIRST),
        run_counts(&mut db, FIRST),
        file_count(&mut db, FIRST),
        owner_client
            .read_conversation(f.board, FIRST, 0)
            .unwrap()
            .posts
            .len(),
    );
    assert_eq!(
        after_replay, before_replay,
        "idempotent publish replay adds no notifications, automations, files or posts"
    );
}
