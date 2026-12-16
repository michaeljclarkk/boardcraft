//! One listener must accept both the browser session and native bearer login.
#[allow(dead_code)]
#[path = "fixture/mod.rs"]
mod fixture;

use boardcraft_account::Role;
use boardcraft_board::{Board, BoardId, ItemId, store};
use boardcraft_mobile_edit_client::{
    CreateBoard, CreateMyWorkItem, EditClient, EditError, MyWorkBucketKind, MyWorkInput,
    QuickSearchKind, SaveMyWorkPreferences, SaveProfileTitle, WorkspaceAsset,
    WorkspaceCollaborator, WorkspaceDetails, gql,
};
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

#[test]
fn new_board_creates_one_visible_structure_when_the_save_is_retried() {
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let owner = fixture::seed_account_on(&mut db, "board-owner", "password", Role::Owner);
    fixture::seed_account_on(&mut db, "board-member", "password", Role::Member);
    fixture::seed_account_on(&mut db, "other-owner", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         VALUES($1,$2,'Review',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    let existing = BoardId::new(Uuid::new_v4()).unwrap();
    store::create_board(&mut db, &Board::new(existing)).unwrap();
    let host = Host::start_with_navigation(&schema.config, existing).unwrap();
    let sign_in = |name| {
        let token = boardcraft_account::sign_in(&schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let native = sign_in("board-owner");
    let member = sign_in("board-member");
    let input = CreateBoard {
        id: Uuid::new_v4(),
        workspace_id: workspace,
        name: "  Design review  ".into(),
    };
    assert_eq!(
        member.create_board(&input),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        native.create_board(&CreateBoard {
            name: "  ".into(),
            ..input.clone()
        }),
        Err(EditError::InvalidDraft)
    );
    assert!(member.list_boards().unwrap().is_empty());
    assert!(
        db.query_opt("SELECT 1 FROM boards WHERE id=$1", &[&input.id])
            .unwrap()
            .is_none()
    );
    // Drop the first receipt, as if the response was lost after commit.
    native.create_board(&input).unwrap();
    let created = sign_in("board-owner").create_board(&input).unwrap();
    assert_eq!(created.id, input.id);
    assert_eq!(created.workspace_id, workspace);
    assert_eq!(created.name, "Design review");
    assert_eq!(
        sign_in("other-owner").create_board(&input),
        Err(EditError::Conflict)
    );
    assert_eq!(member.list_boards().unwrap(), vec![created]);
    let table = member.read_main_table_structure(input.id).unwrap();
    let [group] = table.groups() else {
        panic!("New board must have one group");
    };
    assert_eq!(group.name(), "New group");
    assert_eq!(group.item_count(), 0);
    assert!(
        member
            .read_column_structure(input.id)
            .unwrap()
            .columns
            .is_empty()
    );
    let policy = db
        .query_one(
            "SELECT creator_id, kind, position FROM board_policies WHERE board_id=$1",
            &[&input.id],
        )
        .unwrap();
    assert_eq!(policy.get::<_, Uuid>(0), owner);
    assert_eq!(policy.get::<_, &str>(1), "main");
    assert_eq!(policy.get::<_, i32>(2), 0);
}

#[test]
fn home_workspace_search_reads_past_the_preview_and_keeps_visibility() {
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let owner = fixture::seed_account_on(&mut db, "workspace-owner", "password", Role::Owner);
    fixture::seed_account_on(&mut db, "workspace-reader", "password", Role::Member);
    let workspaces: Vec<_> = (0..21).map(|_| Uuid::new_v4()).collect();
    let closed = Uuid::new_v4();
    let inactive = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         SELECT id,$1::uuid,'Workspace '||ordinal,ordinal::int,true,true
         FROM unnest($2::uuid[]) WITH ORDINALITY AS entry(id,ordinal)
         UNION ALL VALUES($3::uuid,$1,'Closed',0,true,false),($4::uuid,$1,'Inactive',0,false,true)",
        &[&owner, &workspaces, &closed, &inactive],
    )
    .unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    store::create_board(&mut db, &Board::new(board)).unwrap();
    let host = Host::start_with_navigation(&schema.config, board).unwrap();
    let token =
        boardcraft_account::sign_in(&schema.config, "workspace-reader", "password").unwrap();
    let client = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let visible: Vec<_> = client
        .home()
        .unwrap()
        .workspaces
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(visible, workspaces);
}

#[test]
fn workspace_details_apply_current_visibility_and_favorites_to_native_and_browser_reads() {
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let owner = fixture::seed_account_on(&mut db, "zeta", "password", Role::Owner);
    let viewer = fixture::seed_account_on(&mut db, "observer", "password", Role::Viewer);
    let other = fixture::seed_account_on(&mut db, "outsider", "password", Role::Owner);
    let workspace = Uuid::new_v4();
    let closed = Uuid::new_v4();
    let inactive = Uuid::new_v4();
    for (id, name, active, open) in [
        (workspace, "Review", true, true),
        (closed, "Closed", true, false),
        (inactive, "Inactive", false, true),
    ] {
        db.execute(
            "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
             VALUES($1,$2,$3,0,$4,$5)",
            &[&id, &owner, &name, &active, &open],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO workspace_members(workspace_id,account_id) VALUES($1,$2),($1,$3)",
        &[&workspace, &owner, &viewer],
    )
    .unwrap();
    db.execute(
        "INSERT INTO personal_profiles(account_id,title) VALUES($1,'Design lead')",
        &[&owner],
    )
    .unwrap();

    let template = Uuid::new_v4();
    let legacy = Uuid::new_v4();
    let private = Uuid::new_v4();
    let archived = Uuid::new_v4();
    for (id, name, position, kind, creator, active) in [
        (legacy, "Zebra", 1, "main", viewer, true),
        (template, "Able", 1, "main", owner, true),
        (private, "Private details", 0, "private", other, true),
        (archived, "Archived details", 0, "main", owner, false),
    ] {
        store::create_board(&mut db, &Board::new(BoardId::new(id).unwrap())).unwrap();
        db.execute(
            "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
             VALUES($1,$2,$3,$4,$5,$6,$7)",
            &[&id, &workspace, &name, &position, &kind, &creator, &active],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE board_policies SET created_at='2025-01-03 12:30:12.5+10',
            modified_at='2025-02-05 20:10:00-05', folder='Design', is_template=true
            WHERE board_id IN ($1,$2,$3)",
        &[&template, &private, &archived],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_favorites(account_id,board_id) VALUES($1,$2),($3,$4)",
        &[&owner, &template, &viewer, &legacy],
    )
    .unwrap();

    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<title>Review</title>").unwrap();
    std::fs::write(dist.path().join("shell.js"), "").unwrap();
    std::fs::write(dist.path().join("shell_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();
    let host = Host::start_application(
        &schema.config,
        BoardId::new(template).unwrap(),
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        dist.path(),
    )
    .unwrap();
    let sign_in = |name| {
        let token = boardcraft_account::sign_in(&schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let native = sign_in("zeta");
    let expected = WorkspaceDetails {
        assets: vec![
            WorkspaceAsset {
                board_id: template,
                creator: Some("zeta".into()),
                created_at: Some("2025-01-03T02:30:12.500000Z".into()),
                modified_at: Some("2025-02-06T01:10:00.000000Z".into()),
                folder: Some("Design".into()),
                is_template: true,
                favorite: true,
            },
            WorkspaceAsset {
                board_id: legacy,
                creator: Some("observer".into()),
                created_at: None,
                modified_at: None,
                folder: None,
                is_template: false,
                favorite: false,
            },
        ],
        collaborators: Some(vec![
            WorkspaceCollaborator {
                name: "observer".into(),
                title: None,
                email: Some("observer@example.invalid".into()),
                owner: false,
            },
            WorkspaceCollaborator {
                name: "zeta".into(),
                title: Some("Design lead".into()),
                email: Some("zeta@example.invalid".into()),
                owner: true,
            },
        ]),
    };
    assert_eq!(native.workspace_details(workspace).unwrap(), expected);
    assert!(native.workspace_details(closed).unwrap().assets.is_empty());
    assert_eq!(native.workspace_details(inactive), Err(EditError::Missing));
    let outsider = sign_in("outsider");
    assert_eq!(outsider.workspace_details(closed), Err(EditError::Missing));
    assert_eq!(
        outsider.workspace_details(Uuid::new_v4()),
        Err(EditError::Missing)
    );
    assert_eq!(
        outsider.workspace_details(workspace).unwrap().assets[0].board_id,
        private
    );

    let origin = format!("http://127.0.0.1:{}", host.port);
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"observer","password":"password"}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let web_read = || {
        let call = gql::translate(
            "GET",
            &format!("/navigation/workspaces/{workspace}/details"),
            None,
        )
        .unwrap();
        let response = send(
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
        assert_eq!(response.status, 200);
        gql::decode::<WorkspaceDetails>(&call, &serde_json::from_str(&response.body).unwrap())
            .map(|(details, _)| details)
    };
    let mut expected_viewer = expected;
    expected_viewer.assets[0].favorite = false;
    expected_viewer.assets[1].favorite = true;
    assert_eq!(web_read().unwrap(), expected_viewer);
    db.execute(
        "UPDATE workspaces SET is_open=false WHERE id=$1",
        &[&workspace],
    )
    .unwrap();
    assert_eq!(web_read().unwrap(), expected_viewer);
    db.execute(
        "DELETE FROM workspace_members WHERE workspace_id=$1 AND account_id=$2",
        &[&workspace, &viewer],
    )
    .unwrap();
    assert_eq!(web_read(), Err(EditError::Missing));
}

#[test]
fn my_work_pages_and_writes_use_the_current_account_and_accepted_revision() {
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let owner = fixture::seed_account_on(&mut db, "alex", "password", Role::Owner);
    let viewer = fixture::seed_account_on(&mut db, "observer", "password", Role::Viewer);
    let board = Uuid::new_v4();
    let fallback = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
         VALUES($1,$2,'Demo',0,true,true)",
        &[&workspace, &owner],
    )
    .unwrap();
    let people = Uuid::new_v4();
    let date = Uuid::new_v4();
    let status = Uuid::new_v4();
    let fallback_people = Uuid::new_v4();
    for (id, name, people_column) in [
        (board, "Limited demo", people),
        (fallback, "Open demo", fallback_people),
    ] {
        store::create_board(&mut db, &Board::new(BoardId::new(id).unwrap())).unwrap();
        db.execute(
            "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
             VALUES($1,$2,$3,0,$4,$5,true)",
            &[
                &id,
                &workspace,
                &name,
                &if id == board { "private" } else { "main" },
                &owner,
            ],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'People','people',1)",
            &[&id, &people_column]
        ).unwrap();
    }
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position,my_work_field)
         VALUES($1,$2,'Due','date',2,'due'),($1,$3,'Status','status',3,'status')",
        &[&board, &date, &status],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&board, &viewer],
    )
    .unwrap();
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<title>Demo</title>").unwrap();
    std::fs::write(dist.path().join("shell.js"), "").unwrap();
    std::fs::write(dist.path().join("shell_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();
    let host = Host::start_application(
        &schema.config,
        BoardId::new(board).unwrap(),
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        dist.path(),
    )
    .unwrap();
    let sign_in = |name| {
        let token = boardcraft_account::sign_in(&schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let alex = sign_in("alex");
    let another = sign_in("alex");
    let observer = sign_in("observer");
    let group = alex.my_work_create_groups(board).unwrap().remove(0).id;
    assert!(observer.my_work_create_groups(board).is_err());
    let create = |name: &str| CreateMyWorkItem {
        id: Uuid::new_v4(),
        board_id: board,
        group_id: group.clone(),
        name: name.into(),
    };
    let first = create("First demo item");
    let second = create("Second demo item");
    assert!(observer.create_my_work_item(&first).is_err());
    // The creator loses the acknowledgement and retries on a second connection.
    drop(alex.create_my_work_item(&first));
    let accepted = another.create_my_work_item(&first).unwrap();
    assert_eq!(accepted.id, first.id);
    assert_eq!(accepted.revision, 2);
    alex.create_my_work_item(&second).unwrap();
    let today = "((CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane')::date)";
    db.execute(
        &format!(
            "INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value)
             VALUES($1,$2,$3,'date',2,{today}),($1,$2,$4,'date',2,{today})"
        ),
        &[&board, &date, &first.id, &second.id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,value)
         VALUES($1,$2,$3,'status',2,'done')",
        &[&board, &status, &first.id],
    )
    .unwrap();
    let read = MyWorkInput {
        bucket: Some(MyWorkBucketKind::Today),
        offset: 0,
        page_size: 1,
    };
    let page = alex.my_work(&read).unwrap();
    assert_eq!(page.buckets[0].total_count, 2);
    assert_eq!(page.buckets[0].next_offset, Some(1));
    let last = alex
        .my_work(&MyWorkInput {
            offset: 1,
            ..read.clone()
        })
        .unwrap();
    assert_eq!(last.buckets[0].items.len(), 1);
    assert!(page.buckets[0].items[0].id < last.buckets[0].items[0].id);
    assert_eq!(last.buckets[0].next_offset, None);
    let beyond = alex
        .my_work(&MyWorkInput {
            offset: 99,
            ..read.clone()
        })
        .unwrap();
    assert_eq!(beyond.buckets[0].total_count, 2);
    assert!(beyond.buckets[0].items.is_empty());
    let change = SaveMyWorkPreferences {
        expected_revision: page.preferences.revision,
        board_ids: vec![],
        person_ids: vec![],
        hide_done: true,
    };
    let saved = alex.save_my_work_preferences(&change).unwrap();
    assert_eq!(another.my_work(&read).unwrap().buckets[0].total_count, 1);
    assert_eq!(another.save_my_work_preferences(&change).unwrap(), saved);
    assert_eq!(
        another.save_my_work_preferences(&SaveMyWorkPreferences {
            hide_done: false,
            ..change
        }),
        Err(EditError::Conflict),
    );
    let fallback_item = alex
        .create_my_work_item(&CreateMyWorkItem {
            id: Uuid::new_v4(),
            board_id: fallback,
            group_id: alex.my_work_create_groups(fallback).unwrap().remove(0).id,
            name: "Still visible on another board".into(),
        })
        .unwrap();
    let fallback_date = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Due','date',2)",
        &[&fallback, &fallback_date],
    )
    .unwrap();
    db.execute(
        &format!(
            "INSERT INTO item_cells(board_id,column_id,item_id,kind,revision,date_value)
            VALUES($1,$2,$3,'date',2,{today})"
        ),
        &[&fallback, &fallback_date, &fallback_item.id],
    )
    .unwrap();
    let watch = SaveMyWorkPreferences {
        expected_revision: 0,
        board_ids: vec![board],
        person_ids: vec![owner.to_string()],
        hide_done: false,
    };
    assert_eq!(
        observer.save_my_work_preferences(&watch).unwrap().revision,
        1
    );
    assert_eq!(observer.my_work(&read).unwrap().buckets[0].total_count, 2);
    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1 AND account_id=$2",
        &[&board, &viewer],
    )
    .unwrap();
    let restricted = observer.my_work(&read).unwrap();
    assert_eq!(restricted.preferences.board_ids, vec![board]);
    assert!(restricted.boards.iter().all(|choice| choice.id != board));
    assert_eq!(restricted.buckets[0].total_count, 0);
    assert!(
        observer
            .save_my_work_preferences(&SaveMyWorkPreferences {
                expected_revision: 1,
                hide_done: true,
                ..watch
            })
            .is_ok()
    );
    observer
        .save_my_work_preferences(&SaveMyWorkPreferences {
            expected_revision: 2,
            board_ids: vec![],
            person_ids: vec![owner.to_string()],
            hide_done: true,
        })
        .unwrap();
    let cleared = observer.my_work(&read).unwrap();
    assert_eq!(cleared.buckets[0].total_count, 1);
    assert_eq!(cleared.buckets[0].items[0].id, fallback_item.id);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_cells WHERE column_id=$1 AND item_id=$2 AND people=$3",
            &[&people, &first.id, &vec![owner.to_string()]]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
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

#[test]
fn team_directory_rechecks_roles_revisions_membership_and_restart() {
    use DirectoryAction::*;
    use boardcraft_mobile_edit_client::teams::*;
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let admin = fixture::seed_account_on(&mut db, "administrator", "password", Role::Owner);
    let member = fixture::seed_account_on(&mut db, "member", "password", Role::Member);
    fixture::seed_account_on(&mut db, "viewer", "password", Role::Viewer);
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    store::create_board(&mut db, &Board::new(board)).unwrap();
    let host = Host::start_with_navigation(&schema.config, board).unwrap();
    let login = |name| {
        let token = boardcraft_account::sign_in(&schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let a = login("administrator");
    let m = login("member");
    let v = login("viewer");
    let team = Uuid::new_v4();
    let users = |client: &EditClient, action| {
        client
            .directory(DirectoryRequest {
                query: DirectoryQuery {
                    users: true,
                    ..Default::default()
                },
                action,
            })
            .unwrap()
    };
    let teams = |client: &EditClient, action| {
        client
            .directory(DirectoryRequest {
                query: DirectoryQuery {
                    team: Some(team),
                    ..Default::default()
                },
                action,
            })
            .unwrap()
    };
    assert!(users(&m, None).error.unwrap().contains("ACCESS"));
    let save = |id, revision, active, role: &str| {
        Some(SaveUser {
            id,
            revision,
            active,
            role: role.into(),
            username: "Taylor".into(),
            email: String::new(),
            password: if id.is_none() {
                "password".into()
            } else {
                String::new()
            },
        })
    };
    let page = users(&a, save(None, 0, true, "guest"));
    assert!(page.error.is_none(), "{:?}", page.error);
    let id = page
        .users
        .iter()
        .find(|u| u.username == "Taylor")
        .unwrap()
        .id;
    let initial_guest = login("Taylor");
    assert!(initial_guest.list_users("").is_err());
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Directory',0,true,true)", &[&workspace,&admin]).unwrap();
    db.execute("INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) VALUES($1,$2,'Team board',0,'main',$3,true)", &[&board.as_uuid(),&workspace,&admin]).unwrap();
    assert_eq!(m.list_boards().unwrap().len(), 1);
    assert!(initial_guest.list_boards().unwrap().is_empty());
    assert!(
        teams(&initial_guest, None)
            .error
            .unwrap()
            .starts_with("ACCESS:")
    );
    db.execute(
        "UPDATE board_policies SET kind='shareable' WHERE board_id=$1",
        &[&board.as_uuid()],
    )
    .unwrap();
    assert!(initial_guest.list_boards().unwrap().is_empty());
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&board.as_uuid(), &id],
    )
    .unwrap();
    assert_eq!(initial_guest.list_boards().unwrap().len(), 1);
    db.execute(
        "UPDATE board_policies SET kind='private' WHERE board_id=$1",
        &[&board.as_uuid()],
    )
    .unwrap();
    assert!(initial_guest.list_boards().unwrap().is_empty());
    let end = |confirmed| {
        Some(EndSessions {
            id,
            revision: 1,
            confirmed,
        })
    };
    assert!(users(&a, end(false)).error.is_some());
    assert!(
        users(
            &a,
            Some(EndSessions {
                id: admin,
                revision: 1,
                confirmed: true
            })
        )
        .error
        .is_some()
    );
    assert!(
        users(
            &a,
            Some(EndSessions {
                id,
                revision: 2,
                confirmed: true
            })
        )
        .error
        .unwrap()
        .contains("CONFLICT")
    );
    assert!(
        users(
            &a,
            Some(DeleteUser {
                id: admin,
                revision: 1
            })
        )
        .error
        .is_some()
    );
    assert_eq!(users(&a, end(true)).ended_sessions, Some(1));
    assert!(
        initial_guest
            .directory(DirectoryRequest {
                query: Default::default(),
                action: None
            })
            .is_err()
    );
    let guest = login("Taylor");
    assert!(users(&a, save(None, 0, true, "guest")).error.is_some());
    assert!(
        users(&a, save(Some(id), 1, false, "viewer"))
            .error
            .is_none()
    );
    assert!(
        guest
            .directory(DirectoryRequest {
                query: Default::default(),
                action: None
            })
            .is_err()
    );
    assert!(
        users(&a, save(Some(id), 1, true, "member"))
            .error
            .unwrap()
            .contains("CONFLICT")
    );
    assert!(users(&a, save(Some(id), 2, true, "member")).error.is_none());
    assert!(
        users(&a, Some(DeleteUser { id, revision: 3 }))
            .error
            .is_none()
    );
    for name in ["member", "unknown"] {
        let reset = send(
            host.port,
            "POST",
            "/session/forgot-password",
            &[],
            &json!({"login":name}).to_string(),
        );
        assert_eq!(reset.status, 200);
    }
    let reset = users(&a, None)
        .users
        .into_iter()
        .find(|u| u.id == member)
        .unwrap();
    assert!(reset.reset_requested);
    let change_password = SaveUser {
        id: Some(member),
        revision: reset.revision,
        active: true,
        role: "member".into(),
        username: "Renamed".into(),
        email: "renamed@example.invalid".into(),
        password: "next".into(),
    };
    assert!(users(&a, Some(change_password)).error.is_none());
    assert!(
        m.directory(DirectoryRequest {
            query: Default::default(),
            action: None
        })
        .is_err()
    );
    let token =
        boardcraft_account::sign_in(&schema.config, "renamed@example.invalid", "next").unwrap();
    let m = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    db.execute("INSERT INTO accounts(id,username,email,role,active) SELECT gen_random_uuid(),'Directory '||i::text,'','viewer',true FROM generate_series(1,51) i",&[]).unwrap();
    let filtered = a
        .directory(DirectoryRequest {
            query: DirectoryQuery {
                users: true,
                search: "dIrEcToRy".into(),
                role: "viewer".into(),
                offset: 50,
                ..Default::default()
            },
            action: None,
        })
        .unwrap();
    assert_eq!((filtered.total, filtered.users.len()), (51, 1));
    let create = CreateTeam {
        id: team,
        name: "Sales".into(),
        avatar: None,
        members: vec![],
    };
    assert!(teams(&v, Some(create.clone())).error.is_some());
    let created = teams(&a, Some(create.clone()));
    assert!(created.error.is_none(), "{:?}", created.error);
    assert_eq!(teams(&a, Some(create)).detail.unwrap().team.revision, 1);
    let request = Uuid::new_v4();
    assert!(
        teams(&m, Some(RequestJoin { team, request }))
            .error
            .is_none()
    );
    assert!(teams(&v, None).detail.unwrap().requests.is_empty());
    let approve = ResolveJoin {
        team,
        request,
        revision: 2,
        decision: JoinDecision::Approve,
    };
    assert!(teams(&a, Some(approve.clone())).error.is_none());
    let inspected = a
        .directory(DirectoryRequest {
            query: DirectoryQuery {
                users: true,
                inspect: Some(member),
                ..Default::default()
            },
            action: None,
        })
        .unwrap();
    assert!(inspected.access.iter().any(|line| line.contains("Sales")));
    let change = |revision, change| {
        Some(ChangeTeam {
            id: team,
            revision,
            change,
        })
    };
    assert!(
        teams(&a, change(3, TeamChange::Remove(admin)))
            .error
            .is_some()
    );
    assert!(
        teams(&a, change(3, TeamChange::Promote(member)))
            .error
            .is_none()
    );
    assert!(
        teams(&a, change(4, TeamChange::Remove(member)))
            .error
            .is_none()
    );
    assert!(teams(&a, Some(approve)).detail.unwrap().team.member);
    assert!(!teams(&m, None).detail.unwrap().team.member);
    assert!(teams(&a, change(5, TeamChange::Delete)).error.is_none());
    assert!(teams(&m, None).error.is_some());
    assert!(teams(&m, change(6, TeamChange::Restore)).error.is_some());
    assert!(teams(&a, change(6, TeamChange::Restore)).error.is_none());
    let request = Uuid::new_v4();
    assert!(
        teams(&m, Some(RequestJoin { team, request }))
            .error
            .is_none()
    );
    assert!(
        teams(
            &m,
            Some(ResolveJoin {
                team,
                revision: 8,
                request,
                decision: JoinDecision::Cancel
            })
        )
        .error
        .is_none()
    );
    let request = Uuid::new_v4();
    assert!(
        teams(&m, Some(RequestJoin { team, request }))
            .error
            .is_none()
    );
    assert!(
        teams(
            &a,
            Some(ResolveJoin {
                team,
                revision: 10,
                request,
                decision: JoinDecision::Reject
            })
        )
        .error
        .is_none()
    );
    assert!(
        teams(&a, change(11, TeamChange::Add(member)))
            .error
            .is_none()
    );
    assert!(
        teams(
            &a,
            change(
                12,
                TeamChange::Edit {
                    name: "Revised".into(),
                    avatar: Some("https://example.invalid".into())
                }
            )
        )
        .error
        .is_some()
    );
    assert!(
        teams(
            &a,
            change(
                12,
                TeamChange::Edit {
                    name: "Revised".into(),
                    avatar: Some("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=".into())
                }
            )
        )
        .error
        .is_none()
    );
    assert!(
        teams(&m, change(13, TeamChange::Remove(member)))
            .error
            .is_none()
    );
    drop(host);
    Host::migrate(&schema.config).unwrap();
    assert_eq!(
        boardcraft_account::ensure_owner(&schema.config, "administrator", "different").unwrap(),
        admin
    );
    let restarted = Host::start_with_navigation(&schema.config, board).unwrap();
    let token = boardcraft_account::sign_in(&schema.config, "administrator", "password").unwrap();
    let fresh = EditClient::with_bearer(restarted.port, token.encoded()).unwrap();
    let restored = teams(&fresh, None).detail.unwrap().team;
    assert_eq!(restored.revision, 14);
    assert!(
        restored
            .avatar
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
}

#[test]
fn team_assignment_and_mentions_use_current_members_without_granting_access() {
    use boardcraft_board::{
        automation as auto,
        store::{ColumnKind, CreateColumn, conversations},
    };
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let actor = fixture::seed_account_on(&mut db, "author", "password", Role::Owner);
    let member = fixture::seed_account_on(&mut db, "recipient", "password", Role::Member);
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let mut seed = Board::new(board);
    seed.add_item(item, "Sketch").unwrap();
    store::create_board(&mut db, &seed).unwrap();
    let team = Uuid::new_v4();
    let people = Uuid::new_v4();
    let principal = format!("team:{team}");
    let mut tx = db.transaction().unwrap();
    tx.execute("INSERT INTO teams(id,name) VALUES ($1,'Sales')", &[&team])
        .unwrap();
    tx.execute(
        "INSERT INTO team_members(team_id,account_id) VALUES ($1,$2),($1,$3)",
        &[&team, &actor, &member],
    )
    .unwrap();
    store::create_column(
        &mut tx,
        board,
        &CreateColumn {
            id: people,
            board_revision: 1,
            column_revision: 0,
            title: "People".into(),
            kind: ColumnKind::People,
            position: 1,
            width: 160,
            button: None,
            auto_number: None,
            progress_tracking: None,
            formula: None,
            mirror: None,
            extraction: None,
            done_status_labels: None,
            labels: None,
        },
    )
    .unwrap();
    let action = auto::Action {
        kind: auto::ActionKind::AssignPeople,
        column_id: Some(people.to_string()),
        value: None,
        person_ids: vec![principal.clone()],
        days: 0,
        recipient: None,
        title: None,
        message: None,
        date_basis: None,
    };
    let notify = auto::Action {
        kind: auto::ActionKind::Notify,
        column_id: Some(people.to_string()),
        value: None,
        person_ids: vec![],
        days: 0,
        recipient: Some(auto::Recipient::Assigned),
        title: Some("Sales".into()),
        message: Some("New assignment".into()),
        date_basis: None,
    };
    let saved = auto::save(
        &mut tx,
        board.as_uuid(),
        &auto::SaveInput {
            id: format!("custom-{}", Uuid::new_v4().simple()),
            expected_revision: 0,
            name: "Assign Sales".into(),
            enabled: true,
            definition: auto::Definition {
                trigger: auto::Trigger {
                    kind: auto::TriggerKind::ColumnChanged,
                    column_id: Some("Name".into()),
                    value: None,
                    previous_value: None,
                },
                conditions: vec![],
                conditions_mode: auto::ConditionMode::All,
                action_groups: vec![],
                actions: vec![action, notify],
            },
        },
        actor,
    )
    .unwrap();
    assert_eq!(
        saved.actions[1],
        "Notify Assigned in People: New assignment"
    );
    auto::apply(
        &mut tx,
        board,
        item,
        auto::Event::renamed(actor, "Old", "Sketch"),
    )
    .unwrap();
    assert_eq!(
        tx.query_one(
            "SELECT people FROM item_cells WHERE column_id=$1",
            &[&people]
        )
        .unwrap()
        .get::<_, Vec<String>>(0),
        [principal.clone()]
    );
    let post = |tx: &mut postgres::Transaction<'_>| {
        let item_revision = tx
            .query_one(
                "SELECT revision FROM board_items WHERE id=$1",
                &[&item.as_uuid()],
            )
            .unwrap()
            .get(0);
        conversations::save(
            tx,
            board,
            item,
            actor,
            true,
            &conversations::SavePost {
                id: Uuid::new_v4(),
                parent_id: None,
                item_revision,
                body: format!(
                    r#"<p>Hello <span data-type="mention" data-id="{principal}" data-label="Sales">@Sales</span></p>"#
                ),
                body_format: "html".into(),
                attachments: vec![],
            },
        )
    };
    post(&mut tx).unwrap();
    tx.execute("DELETE FROM team_members WHERE account_id=$1", &[&member])
        .unwrap();
    post(&mut tx).unwrap();
    assert_eq!(
        tx.query_one(
            "SELECT count(*) FROM notification_deliveries WHERE recipient_id=$1",
            &[&member]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    assert_eq!(
        tx.query_one("SELECT count(*) FROM board_subscribers", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    tx.execute("UPDATE teams SET deleted=true WHERE id=$1", &[&team])
        .unwrap();
    assert!(post(&mut tx).is_err());
    assert!(
        auto::apply(
            &mut tx,
            board,
            item,
            auto::Event::renamed(actor, "Sketch", "Next")
        )
        .is_err()
    );
    tx.rollback().unwrap();
}
