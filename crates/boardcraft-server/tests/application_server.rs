//! One listener must accept both the browser session and native bearer login.
#[path = "fixture/mod.rs"]
mod fixture;

use boardcraft_account::Role;
use boardcraft_board::{Board, BoardId, ItemId, store};
use boardcraft_client::{
    CreateBoard, CreateMyWorkItem, EditClient, EditError, MyWorkBucketKind, MyWorkInput,
    QuickSearchKind, SaveMyWorkPreferences, SaveProfileTitle, WorkspaceAsset,
    WorkspaceCollaborator, WorkspaceDetails, gql,
};
use boardcraft_server::Host;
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
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        dist.path(),
        |_| panic!("existing installation"),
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
                board_id: private,
                creator: Some("outsider".into()),
                created_at: Some("2025-01-03T02:30:12.500000Z".into()),
                modified_at: Some("2025-02-06T01:10:00.000000Z".into()),
                folder: Some("Design".into()),
                is_template: true,
                favorite: false,
            },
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
    assert!(
        outsider
            .workspace_details(closed)
            .unwrap()
            .assets
            .is_empty()
    );
    assert_eq!(
        sign_in("observer").workspace_details(closed),
        Err(EditError::Missing)
    );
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
    expected_viewer.assets.remove(0);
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
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        dist.path(),
        |_| panic!("existing installation"),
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
    let authority = if fields.iter().any(|(k, _)| *k == "Host") {
        String::new()
    } else {
        format!("Host: 127.0.0.1:{port}\r\n")
    };
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let content_type = if fields.iter().any(|(k, _)| *k == "Content-Type") {
        ""
    } else {
        "Content-Type: application/json\r\n"
    };
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\n{authority}{content_type}Content-Length: {}\r\n",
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
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        dist.path(),
        |_| panic!("existing installation"),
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
    let port = host.port;
    drop(host);
    let restarted = Host::start_application(
        &schema.config,
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
        dist.path(),
        |_| panic!("existing installation"),
    )
    .unwrap();
    assert_eq!(
        send(restarted.port, "GET", "/web/api/session", &web_fields, "").status,
        200
    );
    assert_eq!(
        send(
            port,
            "GET",
            "/web/api/session",
            &[
                ("Cookie", &cookie),
                ("Boardcraft-Web", &Uuid::new_v4().to_string())
            ],
            ""
        )
        .status,
        401
    );
    assert_eq!(
        send(port, "POST", "/web/api/session/logout", &web_fields, "").status,
        200
    );
    assert_eq!(
        send(port, "GET", "/web/api/session", &web_fields, "").status,
        401
    );
}

#[test]
fn team_directory_rechecks_roles_revisions_membership_and_restart() {
    use DirectoryAction::*;
    use boardcraft_client::teams::*;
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
    // A roster identity has no login until the owner configures it. Keep its
    // stable account ID and historical link through activation and renaming.
    let imported = Uuid::new_v4();
    db.execute("INSERT INTO accounts(id,username,email,role,active) VALUES($1,'Roster','roster@example.invalid','member',false)", &[&imported]).unwrap();
    db.execute(
        "INSERT INTO monday_people(source_id,account_id) VALUES('email:roster@example.invalid',$1)",
        &[&imported],
    )
    .unwrap();
    assert!(boardcraft_account::sign_in(&schema.config, "Roster", "password").is_err());
    let row = users(&a, None)
        .users
        .into_iter()
        .find(|u| u.id == imported)
        .unwrap();
    assert!(row.needs_password && !row.active);
    let setup = SaveUser {
        id: Some(imported),
        revision: row.revision,
        active: true,
        role: "member".into(),
        username: "Roster member".into(),
        email: "roster@example.invalid".into(),
        password: "password".into(),
    };
    assert!(users(&m, Some(setup.clone())).error.is_some());
    let page = users(&a, Some(setup));
    assert!(page.error.is_none(), "{:?}", page.error);
    assert!(
        page.users
            .iter()
            .any(|u| u.id == imported && u.active && !u.needs_password)
    );
    assert!(
        boardcraft_account::sign_in(&schema.config, "roster@example.invalid", "password").is_ok()
    );
    assert_eq!(
        db.query_one(
            "SELECT account_id FROM monday_people WHERE source_id='email:roster@example.invalid'",
            &[]
        )
        .unwrap()
        .get::<_, Uuid>(0),
        imported
    );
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
        std::slice::from_ref(&principal)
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

#[test]
fn workspace_lifecycle_retains_boards_and_checks_access() {
    use boardcraft_client::teams::{DirectoryAction, DirectoryRequest, WorkspaceChange::*};
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    fixture::seed_account_on(&mut db, "admin", "password", Role::Owner);
    fixture::seed_account_on(&mut db, "member", "password", Role::Member);
    let existing = BoardId::new(Uuid::new_v4()).unwrap();
    store::create_board(&mut db, &Board::new(existing)).unwrap();
    let host = Host::start_with_navigation(&schema.config, existing).unwrap();
    let login = |name| {
        let token = boardcraft_account::sign_in(&schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let admin = login("admin");
    let member = login("member");
    let workspace = Uuid::new_v4();
    let send = |client: &EditClient, change| {
        let id = if matches!(change, Recovery) {
            Uuid::nil()
        } else {
            workspace
        };
        client
            .directory(DirectoryRequest {
                query: Default::default(),
                action: Some(DirectoryAction::WorkspaceAccess { id, change }),
            })
            .unwrap()
    };
    let create = Create {
        name: "  Planning  ".into(),
    };
    assert!(send(&member, create.clone()).error.is_some());
    assert!(
        send(
            &admin,
            Create {
                name: "🧭".repeat(81)
            }
        )
        .error
        .is_some()
    );
    let receipt = send(&admin, create.clone()).workspaces;
    assert_eq!(receipt[0].name, "Planning");
    assert_eq!(receipt[0].id, workspace);
    assert!(receipt[0].active && receipt[0].open);
    assert_eq!(send(&admin, create.clone()).workspaces, receipt);
    assert_eq!(send(&member, Read).workspaces, receipt);
    let rename = Rename {
        name: "Delivery".into(),
        revision: receipt[0].revision,
    };
    assert!(send(&member, rename.clone()).error.is_some());
    let renamed = send(&admin, rename.clone()).workspaces;
    assert_eq!(renamed[0].name, "Delivery");
    assert!(send(&admin, rename).error.is_some());
    let board = admin
        .create_board(&CreateBoard {
            id: Uuid::new_v4(),
            workspace_id: workspace,
            name: "Retained board".into(),
        })
        .unwrap();
    assert_eq!(member.list_boards().unwrap(), vec![board.clone()]);
    // Approval is restricted by the legacy identifier, never by its editable label.
    use boardcraft_client::{CellEdit, CellValue};
    let approval = Uuid::new_v4();
    let ordinary = Uuid::new_v4();
    let item = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,legacy_field,position,width)
         VALUES($1,$2,'Decision','checkbox','approved',1,58),($1,$3,'Approved','checkbox',NULL,2,120)",
        &[&board.id,&approval,&ordinary],
    ).unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT $1,$2,id,'Decision',0 FROM board_groups WHERE board_id=$2 LIMIT 1",
        &[&item, &board.id],
    )
    .unwrap();
    let approved = admin.connection_preview(board.id, item).unwrap();
    assert!(approved.can_approve && !approved.columns.can_manage);
    let limited = member.connection_preview(board.id, item).unwrap();
    assert!(limited.can_edit && !limited.can_approve);
    let change = |revision| CellEdit {
        revision,
        value: CellValue::Checkbox(Some(true)),
    };
    assert_eq!(
        member.save_cell(board.id, approval, item, &change(1)),
        Err(EditError::PermissionDenied)
    );
    member
        .save_cell(board.id, ordinary, item, &change(1))
        .unwrap();
    let accepted = admin
        .save_cell(board.id, approval, item, &change(2))
        .unwrap();
    assert_eq!(accepted.value, CellValue::Checkbox(Some(true)));
    assert_eq!(
        admin
            .save_cell(board.id, approval, item, &change(2))
            .unwrap(),
        accepted
    );
    // A scalar patch may use an older observed revision.
    // An invented future baseline must be rejected.
    let stale = CellEdit {
        revision: 2,
        value: CellValue::Checkbox(Some(false)),
    };
    let cleared = admin.save_cell(board.id, approval, item, &stale).unwrap();
    assert_eq!(cleared.value, CellValue::Checkbox(Some(false)));
    assert_eq!(
        admin.save_cell(board.id, approval, item, &change(cleared.revision + 1)),
        Err(EditError::Conflict)
    );
    assert_eq!(
        member
            .read_columns(board.id)
            .unwrap()
            .cells
            .iter()
            .find(|c| c.column_id == approval)
            .unwrap()
            .value,
        cleared.value
    );
    let delete = Delete {
        revision: renamed[0].revision,
    };
    assert!(send(&member, delete.clone()).error.is_some());
    let deleted = send(&admin, delete).workspaces;
    assert!(!deleted[0].active);
    assert_eq!(send(&admin, create).workspaces, deleted);
    for client in [&admin, &member] {
        assert!(client.list_boards().unwrap().is_empty());
        assert!(send(client, Read).error.is_some());
        assert!(matches!(
            client.read_main_table_structure(board.id),
            Err(EditError::PermissionDenied)
        ));
    }
    assert!(send(&member, Recovery).error.is_some());
    assert_eq!(send(&admin, Recovery).workspaces, deleted);
    assert!(
        send(
            &admin,
            Restore {
                revision: renamed[0].revision
            }
        )
        .error
        .is_some()
    );
    let restore = Restore {
        revision: deleted[0].revision,
    };
    assert!(send(&member, restore.clone()).error.is_some());
    let restored = send(&admin, restore).workspaces;
    assert!(restored[0].active && restored[0].open);
    assert_eq!(restored[0].name, "Delivery");
    assert!(send(&admin, Recovery).workspaces.is_empty());
    assert_eq!(member.list_boards().unwrap(), vec![board.clone()]);
    member.read_main_table_structure(board.id).unwrap();
}

#[test]
fn accounts_sharing_permissions_and_personal_key_lifecycle() {
    use KeyOperation::*;
    use WorkspaceChange::{Member, SetOpen};
    use base64::Engine;
    use boardcraft_client::teams::*;
    boardcraft_server::configure_protection(
        &base64::engine::general_purpose::STANDARD.encode([27; 32]),
    )
    .unwrap();
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    let owner = fixture::seed_account_on(&mut db, "owner", "password", Role::Owner);
    let member = fixture::seed_account_on(&mut db, "member", "password", Role::Member);
    let viewer = fixture::seed_account_on(&mut db, "viewer", "password", Role::Viewer);
    let guest = fixture::seed_account_on(&mut db, "guest", "password", Role::Guest);
    let workspace = Uuid::new_v4();
    db.execute(
        "INSERT INTO workspaces VALUES($1,$2,'Access',0,true,false,0)",
        &[&workspace, &member],
    )
    .unwrap();
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    store::create_board(&mut db, &Board::new(board)).unwrap();
    db.execute("INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) VALUES($1,$2,'Test',0,'private',$3,true)",&[&board.as_uuid(),&workspace,&member]).unwrap();
    let host = Host::start_with_navigation(&schema.config, board).unwrap();
    let login = |name| {
        let token = boardcraft_account::sign_in(&schema.config, name, "password").unwrap();
        EditClient::with_bearer(host.port, token.encoded()).unwrap()
    };
    let a = login("owner");
    let m = login("member");
    let v = login("viewer");
    let g = login("guest");
    let query = |client: &EditClient, action: Option<DirectoryAction>| {
        client
            .directory(DirectoryRequest {
                query: DirectoryQuery {
                    permissions: action.is_none(),
                    ..Default::default()
                },
                action,
            })
            .unwrap()
    };
    assert!(query(&a, None).error.is_none());
    assert!(query(&v, None).error.is_some());
    assert_eq!(a.list_boards().unwrap().len(), 1);
    assert!(v.list_boards().unwrap().is_empty());
    let share = |client: &EditClient, change| {
        query(
            client,
            Some(DirectoryAction::WorkspaceAccess {
                id: workspace,
                change,
            }),
        )
    };
    assert!(
        share(
            &m,
            SetOpen {
                open: true,
                revision: 0
            }
        )
        .error
        .is_some()
    );
    assert!(
        share(
            &a,
            Member {
                account: guest,
                joined: true
            }
        )
        .error
        .is_some()
    );
    assert!(
        share(
            &a,
            Member {
                account: member,
                joined: false
            }
        )
        .error
        .is_some()
    );
    assert!(
        share(
            &m,
            Member {
                account: viewer,
                joined: true
            }
        )
        .sharing
        .unwrap()
        .members
        .contains(&viewer)
    );
    assert!(
        share(
            &a,
            SetOpen {
                open: true,
                revision: 0
            }
        )
        .error
        .is_some()
    );
    assert!(v.list_boards().unwrap().is_empty());
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2),($1,$3)",
        &[&board.as_uuid(), &viewer, &guest],
    )
    .unwrap();
    assert_eq!(v.list_boards().unwrap().len(), 1);
    assert!(g.list_boards().unwrap().is_empty());
    db.execute(
        "UPDATE board_policies SET kind='shareable' WHERE board_id=$1",
        &[&board.as_uuid()],
    )
    .unwrap();
    assert_eq!(g.list_boards().unwrap().len(), 1);
    assert!(
        share(
            &v,
            Member {
                account: viewer,
                joined: false
            }
        )
        .error
        .is_none()
    );
    assert!(v.list_boards().unwrap().is_empty());
    assert!(
        share(
            &a,
            SetOpen {
                open: true,
                revision: 2
            }
        )
        .sharing
        .unwrap()
        .open
    );
    assert_eq!(v.list_boards().unwrap().len(), 1);
    let keys = |client: &EditClient, operation, revision| {
        query(
            client,
            Some(DirectoryAction::ApiKey {
                operation,
                revision,
            }),
        )
    };
    assert!(keys(&g, Create, 0).error.is_some());
    let key = keys(&v, Create, 0).key.unwrap().secret.unwrap();
    assert!(keys(&m, Reveal, 1).error.is_some());
    assert!(keys(&v, Status, 0).key.unwrap().secret.is_none());
    assert!(keys(&v, Reveal, 1).key.unwrap().secret.as_ref() == Some(&key));
    let use_key = |value: &str| {
        send(
            host.port,
            "POST",
            "/graphql",
            &[("Authorization", &format!("Bearer {value}"))],
            r#"{"query":"{ navigation { boards { id } } }"}"#,
        )
    };
    let reply = use_key(&key);
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains(&board.as_uuid().to_string()));
    assert!(keys(&v, Status, 0).key.unwrap().used.is_some());
    assert!(keys(&v, Regenerate, 0).error.is_some());
    let call = |key: &str, path: &str, body: Value| {
        send(
            host.port,
            "POST",
            path,
            &[("Authorization", &format!("Bearer {key}"))],
            &body.to_string(),
        )
    };
    let rpc = |name: &str, arguments: Value| json!({"jsonrpc":"2.0","method":"tools/call","id":1,"params":{"name":name,"arguments":arguments}});
    let session = boardcraft_account::sign_in(&schema.config, "owner", "password").unwrap();
    let graph = |token: &str, q: &str| {
        let response = call(token, "/graphql", json!({"query":q}));
        serde_json::from_str::<Value>(&response.body).unwrap()
    };
    let read = "{accountProfile{displayName revision} accountUserDefaults{revision landingPage inbox{mentions}} accountPermissions{name rows{label detail admin member viewer guest}} managedAccountDirectory(offset:0){matchingCount} teams(take:1){totalCount}}";
    let initial = graph(session.encoded(), read);
    let status = "{apiKey{id revision exists prefix createdAt lastUsedAt role userId}}";
    let encoded = session.encoded();
    let guest_token = boardcraft_account::sign_in(&schema.config, "guest", "password")
        .unwrap()
        .encoded()
        .to_owned();
    let guest_self = graph(
        &guest_token,
        "{currentUser{__typename} accountProfile{displayName}}",
    );
    assert!(
        guest_self["data"]["accountProfile"]["displayName"].is_string(),
        "{guest_self}"
    );
    assert_eq!(
        call(
            &guest_token,
            "/graphql",
            json!({"query":"{sidekickSettings{personal{name}}}"})
        )
        .status,
        403
    );
    use boardcraft_client::PalEdit;
    let get_pal = || {
        a.pal_settings(PalEdit::Read {
            refresh_models: false,
        })
        .unwrap()
    };
    let initial_pal = get_pal();
    assert_eq!(initial_pal.providers.len(), 3);
    assert_eq!(initial_pal.available_tools.len(), 5);
    assert!(initial_pal.providers.iter().all(|p| !p.has_key));
    let mut personal = initial_pal.personal;
    assert_eq!(personal.provider, "OPEN_AI");
    personal.name = "  Project Pal  ".into();
    personal.tools = vec!["read_work".into(), "calendar".into()];
    personal.model = "gpt-5.4-mini".into();
    personal.reasoning = Some("medium".into());
    let accepted = a.pal_settings(PalEdit::Personal(personal.clone())).unwrap();
    assert_eq!(accepted.personal.name, "Project Pal");
    assert_eq!(get_pal().personal.tools, personal.tools);
    assert!(a.pal_settings(PalEdit::Personal(personal)).is_err());
    let mut invalid = accepted.personal;
    invalid.tools.push("calendar".into());
    assert!(a.pal_settings(PalEdit::Personal(invalid)).is_err());
    assert_eq!(
        m.pal_settings(PalEdit::Read {
            refresh_models: false
        })
        .unwrap()
        .personal
        .revision,
        0
    );
    assert_eq!(
        graph(&key, "{sidekickSettings{personal{name}}}")["errors"][0]["extensions"]["code"],
        "ACCESS"
    );
    assert!(
        a.pal_settings(PalEdit::Provider {
            provider: "OPEN_AI".into(),
            model: "gpt-4.1".into(),
            api_key: Some("short".into()),
            expected_revision: 0
        })
        .is_err()
    );
    let remove = PalEdit::Remove {
        provider: "OPEN_AI".into(),
        expected_revision: 0,
    };
    assert_eq!(
        a.pal_settings(remove.clone()).unwrap().providers[0].revision,
        1
    );
    assert!(a.pal_settings(remove).is_err());
    assert_eq!(graph(encoded, status)["data"]["apiKey"]["exists"], false);
    assert_eq!(
        graph(&key, status)["errors"][0]["extensions"]["code"],
        "ACCESS"
    );
    let issued = graph(
        encoded,
        "mutation{createApiKey(expectedRevision:0){token key{id revision exists}}}",
    );
    let token = issued["data"]["createApiKey"]["token"].as_str().unwrap();
    assert_eq!(
        graph(encoded, "mutation{createApiKey(expectedRevision:1){token}}")["errors"][0]["extensions"]
            ["code"],
        "CONFLICT"
    );
    assert_eq!(
        graph(
            encoded,
            "mutation{revealApiKey(expectedRevision:-1){token}}"
        )["errors"][0]["extensions"]["code"],
        "VALIDATION"
    );
    assert!(
        graph(encoded, "mutation{revealApiKey(expectedRevision:1){token}}")["data"]["revealApiKey"]
            ["token"]
            == token
    );
    assert_eq!(
        graph(
            encoded,
            "mutation{regenerateApiKey(expectedRevision:0){token}}"
        )["errors"][0]["extensions"]["code"],
        "CONFLICT"
    );
    let rotated = graph(
        encoded,
        "mutation{regenerateApiKey(expectedRevision:1){token}}",
    );
    assert_eq!(use_key(token).status, 401);
    let current = rotated["data"]["regenerateApiKey"]["token"]
        .as_str()
        .unwrap();
    assert_eq!(use_key(current).status, 200);
    assert!(graph(encoded, status)["data"]["apiKey"]["lastUsedAt"].is_string());
    assert_eq!(
        graph(
            encoded,
            "mutation{revokeApiKey(expectedRevision:2){exists}}"
        )["data"]["revokeApiKey"]["exists"],
        false
    );
    assert!(graph(encoded, status)["data"]["apiKey"]["id"].is_null());
    assert_eq!(
        graph(encoded, "mutation{revealApiKey(expectedRevision:3){token}}")["errors"][0]["extensions"]
            ["code"],
        "NOT_FOUND"
    );
    assert_eq!(use_key(current).status, 401);
    assert_eq!(
        initial["data"]["accountProfile"]["revision"], 1,
        "{initial}"
    );
    assert_eq!(initial["data"]["accountPermissions"][0]["name"], "Boards");
    assert!(graph(&key, read)["errors"].is_array());
    let rename = r#"mutation{saveAccountDisplayName(displayName:"  Testing  ",expectedRevision:1){displayName revision}}"#;
    assert_eq!(
        graph(session.encoded(), rename)["data"]["saveAccountDisplayName"]["displayName"],
        "Testing"
    );
    assert!(graph(session.encoded(), rename)["errors"].is_array());
    let change = "mutation{saveAccountUserDefaults(expectedRevision:1,landingPage:MY_WORK,inbox:{mentions:false,assignments:true,replies:true,reactions:true,automations:false,pushEnabled:true}){landingPage revision}}";
    let saved = graph(session.encoded(), change);
    assert_eq!(
        saved["data"]["saveAccountUserDefaults"]["revision"], 2,
        "{saved}"
    );
    assert!(graph(session.encoded(), change)["errors"].is_array());
    let member_session = boardcraft_account::sign_in(&schema.config, "member", "password").unwrap();
    let imports = "{ csvImports { id ownerId format state } }";
    assert!(graph(session.encoded(), imports)["data"]["csvImports"].is_array());
    assert!(graph(member_session.encoded(), imports)["errors"].is_array());
    let attempt = format!(
        r#"mutation{{importMondayAccount(fileName:"missing-{}.zip",subdomain:"example",skipExisting:false)}}"#,
        Uuid::new_v4()
    );
    let denied = graph(member_session.encoded(), &attempt);
    assert_eq!(denied["errors"][0]["extensions"]["http"], 403, "{denied}");
    let missing = graph(session.encoded(), &attempt);
    assert_eq!(missing["errors"][0]["extensions"]["http"], 422, "{missing}");
    assert_eq!(
        missing["errors"][0]["message"],
        "The ZIP is missing from the server import folder."
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM board_item_imports WHERE format=1",
            &[]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    assert_eq!(
        graph(member_session.encoded(), "{defaultLandingPage}")["data"]["defaultLandingPage"],
        "MY_WORK"
    );
    assert!(graph(member_session.encoded(), read)["errors"].is_array());
    assert!(graph(member_session.encoded(), rename)["errors"].is_array());
    let ownership_page = |client: &EditClient, action: Option<OwnershipAction>| {
        client
            .directory(DirectoryRequest {
                query: DirectoryQuery {
                    ownership: true,
                    users: true,
                    ..Default::default()
                },
                action: action.map(DirectoryAction::Ownership),
            })
            .unwrap()
    };
    assert!(ownership_page(&m, None).error.is_some());
    assert_eq!(
        ownership_page(&a, None).ownership.unwrap().recipients.len(),
        2
    );
    let open = ownership_page(
        &a,
        Some(OwnershipAction::Preview {
            current_owner_id: None,
            recipient_id: owner,
            after: None,
        }),
    );
    let first = &open.ownership.as_ref().unwrap().boards[0];
    assert_eq!(first.board_id, board.as_uuid());
    assert!(first.name.is_none());
    let preview = format!(
        r#"{{boardOwnershipPreview(recipientId:"{owner}"){{boards{{boardId name revision}}}}}}"#
    );
    let result = graph(session.encoded(), &preview);
    let candidate = &result["data"]["boardOwnershipPreview"]["boards"][0];
    assert_eq!(
        candidate["boardId"],
        board.as_uuid().to_string(),
        "{result}"
    );
    assert!(candidate["name"].is_null());
    let assign = |revision: i64| {
        format!(
            r#"mutation{{addBoardOwner(recipientId:"{owner}",selection:[{{boardId:"{}",expectedRevision:{revision}}}]){{changed skipped}}}}"#,
            board.as_uuid()
        )
    };
    let rev = candidate["revision"].as_i64().unwrap();
    assert_eq!(
        graph(session.encoded(), &assign(rev + 1))["data"]["addBoardOwner"]["skipped"],
        1
    );
    assert!(graph(member_session.encoded(), &assign(rev))["errors"].is_array());
    assert_eq!(
        graph(session.encoded(), &assign(rev))["data"]["addBoardOwner"]["changed"],
        1
    );
    assert_eq!(
        graph(session.encoded(), &assign(rev))["data"]["addBoardOwner"]["skipped"],
        1
    );
    let context = rpc("get_user_context", json!({}));
    let monday = json!({"query":"{ boards { id name } }"});
    let v2 = |token: &str, query: &str, variables: Value| {
        let response = call(token, "/v2", json!({"query":query,"variables":variables}));
        serde_json::from_str::<Value>(&response.body).unwrap()
    };
    let catalog = v2(&key, "{ boards { id name groups { id } } }", json!({}));
    let bid = &catalog["data"]["boards"][0]["id"];
    assert!(bid.as_str().is_some(), "{catalog}");
    let create = "mutation($b:ID!){create_item(board_id:$b,item_name:\"First\"){id name}}";
    let vars = json!({"b":bid});
    assert!(v2(&key, create, vars.clone())["errors"].is_array());
    let member_key = keys(&m, Create, 0).key.unwrap().secret.unwrap();
    let created = v2(&member_key, create, vars.clone());
    let item = &created["data"]["create_item"]["id"];
    assert!(item.as_str().is_some(), "{created}");
    let source_row = db
        .query_one(
            "SELECT id,group_id FROM board_items WHERE board_id=$1 AND title='First'",
            &[&board.as_uuid()],
        )
        .unwrap();
    let source_item: Uuid = source_row.get(0);
    let source_group: String = source_row.get(1);
    let selected = format!(
        r#"{{ selectedItems(boardId:"{0}",ids:["{source_item}"]){{name state}} subitems(boardId:"{0}",parentItemId:"{source_item}",offset:0,includeInactive:false){{hasMore}} groupItems(boardId:"{0}",groupId:"{source_group}",offset:0,includeInactiveItems:false,mine:false,includeChildren:true){{items{{id name}} totalCount}} }}"#,
        board.as_uuid()
    );
    let selected_result = graph(member_session.encoded(), &selected);
    assert_eq!(
        selected_result["data"]["selectedItems"][0]["name"], "First",
        "{selected_result}"
    );
    assert_eq!(
        graph(&guest_token, &selected)["data"]["selectedItems"][0]["name"],
        "First"
    );
    assert_eq!(
        selected_result["data"]["subitems"]["hasMore"], false,
        "{selected_result}"
    );
    assert!(
        selected_result["data"]["groupItems"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "First"),
        "{selected_result}"
    );
    let denied = selected.replace(&board.as_uuid().to_string(), &Uuid::new_v4().to_string());
    assert!(graph(member_session.encoded(), &denied)["errors"].is_array());
    let vars = json!({"b":bid,"i":item});
    let single = v2(
        &member_key,
        "mutation($b:ID!,$i:ID!){change_simple_column_value(board_id:$b,item_id:$i,column_id:\"name\",value:\"Second\"){name}}",
        vars.clone(),
    );
    assert_eq!(
        single["data"]["change_simple_column_value"]["name"], "Second",
        "{single}"
    );
    let multiple = v2(
        &member_key,
        r#"mutation($b:ID!,$i:ID!){change_multiple_column_values(board_id:$b,item_id:$i,column_values:"{\"name\":\"Third\"}"){name}}"#,
        vars.clone(),
    );
    assert_eq!(
        multiple["data"]["change_multiple_column_values"]["name"], "Third",
        "{multiple}"
    );
    let post = v2(
        &member_key,
        "mutation($i:ID!){create_update(item_id:$i,body:\"Access test\"){id}}",
        vars.clone(),
    );
    let post_id = post["data"]["create_update"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{post}"));
    let upload = format!(
        "--x\r\nContent-Disposition: form-data; name=\"query\"\r\n\r\nmutation($file: File!) {{ add_file_to_update(update_id:\"{post_id}\",file:$file){{id name}} }}\r\n--x\r\nContent-Disposition: form-data; name=\"map\"\r\n\r\n{{\"0\":\"variables.file\"}}\r\n--x\r\nContent-Disposition: form-data; name=\"0\"; filename=\"access.txt\"\r\n\r\npermission check\r\n--x--\r\n"
    );
    let uploaded = send(
        host.port,
        "POST",
        "/v2/file",
        &[
            ("Authorization", &format!("Bearer {member_key}")),
            ("Content-Type", "multipart/form-data; boundary=x"),
        ],
        &upload,
    );
    assert!(
        uploaded.body.contains("access.txt"),
        "{} {}",
        uploaded.status,
        uploaded.body
    );
    let delete = "mutation($i:ID!){delete_item(item_id:$i){id}}";
    assert!(v2(&member_key, delete, vars.clone())["errors"].is_array());
    let admin_key = keys(&a, Create, 3).key.unwrap().secret.unwrap();
    let probe = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
    let accept = ("Accept", "application/json, text/event-stream");
    assert_eq!(
        send(host.port, "POST", "/mcp", &[accept], probe).status,
        401
    );
    let authority = format!("127.0.0.1:{}", host.port);
    assert_eq!(
        send(
            host.port,
            "POST",
            "/mcp",
            &[
                accept,
                ("Host", "foreign.example:5080"),
                ("X-Forwarded-Host", &authority),
                ("Forwarded", &format!("host=\"{authority}\""))
            ],
            probe
        )
        .status,
        403
    );
    assert_eq!(
        send(
            host.port,
            "POST",
            "/mcp",
            &[
                accept,
                ("Origin", "https://foreign.example"),
                ("Authorization", &format!("Bearer {member_key}"))
            ],
            probe
        )
        .status,
        403
    );
    assert_eq!(
        call(&member_key, "/mcp", json!({"padding":"x".repeat(256*1024)})).status,
        413
    );
    let init = call(
        &member_key,
        "/mcp",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"Boardcraft acceptance older-initialize client","version":"1"}
        }}),
    );
    assert_eq!(
        serde_json::from_str::<Value>(&init.body).unwrap()["result"]["protocolVersion"],
        "2025-06-18"
    );
    assert_eq!(
        call(
            &member_key,
            "/mcp",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .status,
        202
    );
    let list = call(
        &member_key,
        "/mcp",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    );
    let list: Value = serde_json::from_str(&list.body).unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 13);
    for name in [
        "get_graphql_schema",
        "get_type_details",
        "all_api_read",
        "all_api_write",
        "get_user_context",
        "get_board_info",
        "get_board_items_page",
        "get_item",
        "search",
        "save_item",
        "save_cell",
        "save_post",
        "change_items",
    ] {
        assert!(
            tools
                .iter()
                .any(|tool| tool["name"] == name && tool["inputSchema"]["type"] == "object")
        );
    }
    for (name, args) in [
        (
            "all_api_read",
            json!({"query":"mutation{revokeApiKey(expectedRevision:0){exists}}"}),
        ),
        (
            "all_api_write",
            json!({"query":"query{navigation{me{id}}}"}),
        ),
        (
            "all_api_read",
            json!({"query":"query Hidden{...K} fragment K on Query{hidden:apiKey{exists}}"}),
        ),
        (
            "all_api_read",
            json!({"query":"{__typename}","variables":"not-json"}),
        ),
    ] {
        let result = call(&member_key, "/mcp", rpc(name, args));
        assert_eq!(
            serde_json::from_str::<Value>(&result.body).unwrap()["result"]["isError"],
            true
        );
    }
    let nav = "{navigation{me{id role}}}";
    assert_eq!(
        v2(&member_key, nav, json!({}))["data"]["navigation"]["me"]["role"],
        "Member"
    );
    assert_eq!(
        call(&member_key, "/api/imports/graphql", json!({"query":nav})).status,
        403
    );
    let csv = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    let uploaded = store::item_import::upload(&mut tx,board,owner,csv,"grouped.csv",
        b"Team\nName;Subitems;Item ID (auto generated)\nParent;;10\nSubitems;Name;Due;Due\n;Child;2026-12-17;false\n;;1/1\n").unwrap();
    tx.commit().unwrap();
    let preview = json!({"query":"query($id:UUID!){importPreview(id:$id,mondayLayout:true){totalRows excludedRows delimiter suggestedMondayLayout rows{group row parentRow values} columns{name suggestedKind}}}","variables":{"id":csv}});
    let imports = |token: &str, request: Value| {
        let r = call(token, "/api/imports/graphql", request);
        assert_eq!(r.status, 200);
        serde_json::from_str::<Value>(&r.body).unwrap()
    };
    assert!(imports(&member_key, preview.clone())["errors"].is_array());
    let response = imports(&admin_key, preview);
    let p = &response["data"]["importPreview"];
    assert_eq!(p["totalRows"], 2, "{response}");
    assert_eq!(p["excludedRows"], 4);
    assert_eq!(p["rows"][1]["parentRow"], 3);
    assert_eq!(p["rows"][1]["group"], "Team");
    assert_eq!(p["columns"][3]["suggestedKind"], "DATE");
    assert_eq!(p["columns"][4]["suggestedKind"], "CHECKBOX");
    let revision: i64 = db
        .query_one(
            "SELECT revision FROM boards WHERE id=$1",
            &[&board.as_uuid()],
        )
        .unwrap()
        .get(0);
    let validation = json!({"query":"mutation($input:ValidateItemImportInput!){validateItemImport(input:$input){revision state issues{message}}}",
        "variables":{"input":{"id":csv,"revision":uploaded.revision,"configuration":{"boardId":board.as_uuid(),"boardRevision":revision,
            "headerRow":2,"delimiter":"semicolon","itemNameIndex":0,"duplicates":"ADD"}}}});
    let checked = imports(&admin_key, validation.clone());
    assert_eq!(
        checked["data"]["validateItemImport"]["revision"],
        uploaded.revision + 1,
        "{checked}"
    );
    assert!(imports(&admin_key, validation)["errors"].is_array());
    let named = |token: &str, name: &str, args: Value| {
        let response = call(token, "/mcp", rpc(name, args));
        let body: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(body["result"]["isError"], false, "{name} {body}");
        body["result"]["structuredContent"]["data"].clone()
    };
    let bid = board.as_uuid();
    let actor = named(&member_key, "get_user_context", json!({}));
    let fixture = Uuid::new_v4();
    let create_board = json!({
        "query":"mutation($i:SaveBoardInput!){saveBoard(input:$i){id}}",
        "variables":json!({"i":{"id":fixture,"workspaceId":workspace,"expectedRevision":0,"name":"MCP acceptance"}}).to_string()
    });
    for args in [
        create_board.clone(),
        json!({"query":"mutation($i:SaveWorkspaceInput!){saveWorkspace(input:$i){id}}",
               "variables":json!({"i":{"id":Uuid::new_v4(),"expectedRevision":0,"name":"Rejected structure"}}).to_string()}),
    ] {
        let denied = call(&member_key, "/mcp", rpc("all_api_write", args));
        assert_eq!(
            serde_json::from_str::<Value>(&denied.body).unwrap()["result"]["isError"],
            true
        );
    }
    let result = named(&admin_key, "all_api_write", create_board);
    assert_eq!(result["saveBoard"]["id"], json!(fixture));
    let snapshot = call(
        &admin_key,
        "/graphql",
        json!({
            "query":"query($id:UUID!){board(boardId:$id,includeItems:false){board{id name revision} groups{id name}}}",
            "variables":{"id":fixture}
        }),
    );
    let snapshot: Value = serde_json::from_str(&snapshot.body).unwrap();
    assert_eq!(
        snapshot["data"]["board"]["board"]["name"], "MCP acceptance",
        "{snapshot}"
    );
    let new_item = Uuid::new_v4();
    let mut args = json!({"input":{"id":new_item,"boardId":fixture,"groupId":snapshot["data"]["board"]["groups"][0]["id"],
        "expectedRevision":0,"name":"MCP item","approved":false,"assigned":[]}});
    named(&member_key, "save_item", args.clone());
    let read = call(
        &member_key,
        "/graphql",
        json!({
            "query":"query($board:UUID!,$ids:[UUID!]!){selectedItems(boardId:$board,ids:$ids){id name revision}}",
            "variables":{"board":fixture,"ids":[new_item]}
        }),
    );
    assert_eq!(
        serde_json::from_str::<Value>(&read.body).unwrap()["data"]["selectedItems"][0]["name"],
        "MCP item"
    );
    args["input"]["id"] = json!(Uuid::new_v4());
    let denied = call(&key, "/mcp", rpc("save_item", args));
    assert_eq!(
        serde_json::from_str::<Value>(&denied.body).unwrap()["result"]["isError"],
        true
    );
    assert_eq!(
        named(&member_key, "all_api_read", json!({"query":nav}))["navigation"]["me"]["role"],
        "Member"
    );
    assert_eq!(actor["navigation"]["me"]["role"], "Member");
    let text = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Notes','text',9)",
        &[&bid, &text],
    )
    .unwrap();
    let info = named(&member_key, "get_board_info", json!({"boardId":bid}));
    let group = &info["board"]["groups"][0]["id"];
    assert!(group.is_string());
    let note = Uuid::new_v4();
    let save = json!({"input":{"boardId":bid,"id":note,"name":"Boardcraft shape","expectedRevision":0,"groupId":group,"approved":false,"assigned":[]}});
    let created = named(&member_key, "save_item", save);
    assert_eq!(created["saveItem"]["name"], "Boardcraft shape");
    let changed = named(
        &member_key,
        "save_cell",
        json!({"input":{"boardId":bid,"itemId":note,"columnId":text,"text":"before","expectedRevision":created["saveItem"]["revision"]}}),
    );
    assert!(
        changed["saveCell"]["cells"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["text"] == "before")
    );
    let post = Uuid::new_v4();
    let posted = named(
        &member_key,
        "save_post",
        json!({"input":{"id":post,"itemId":note,"html":"<p>Test</p>","expectedRevision":changed["saveCell"]["revision"]}}),
    );
    assert_eq!(posted["savePost"]["id"], json!(post));
    let detail = named(&member_key, "get_item", json!({"id":note}));
    assert_eq!(detail["item"]["posts"][0]["id"], json!(post));
    let page = named(&member_key, "get_board_items_page", json!({"boardId":bid}));
    let mine = named(
        &member_key,
        "get_board_items_page",
        json!({"boardId":bid,"mine":true}),
    );
    assert_eq!(mine["board"]["totalMatches"], 0, "{mine}");
    let all = named(
        &member_key,
        "get_board_items_page",
        json!({"boardId":bid,"includeInactiveItems":true}),
    );
    assert!(
        all["board"]["totalMatches"].as_i64().unwrap()
            >= page["board"]["totalMatches"].as_i64().unwrap()
    );
    let batch = named(
        &admin_key,
        "change_items",
        json!({"input":{"boardId":bid,"operationId":Uuid::new_v4(),"expectedBoardRevision":page["board"]["board"]["revision"],"items":[{"id":note,"expectedRevision":detail["item"]["item"]["revision"]}],"action":"DUPLICATE","destinationGroupId":group}}),
    );
    assert!(
        !batch["changeItems"]["itemIds"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let found = named(
        &member_key,
        "search",
        json!({"input":{"query":"Boardcraft shape","types":["ITEM"]}}),
    );
    assert!(found["globalSearch"]["totalCount"].as_u64().unwrap() > 0);
    let details = named(
        &key,
        "get_type_details",
        json!({"typeName":"SaveCellInput"}),
    );
    assert_eq!(
        details["jsonSchema"]["properties"]["columnId"]["type"],
        "string"
    );
    let deleted = v2(&admin_key, delete, vars);
    assert_eq!(&deleted["data"]["delete_item"]["id"], item, "{deleted}");
    keys(&a, Revoke, 4);
    keys(&m, Revoke, 1);
    for message in [
        context.clone(),
        rpc("get_board_info", json!({"boardId":board.as_uuid()})),
        rpc("get_board_items_page", json!({"boardId":board.as_uuid()})),
        rpc("get_type_details", json!({"typeName":"Query"})),
        rpc("get_graphql_schema", json!({"search":"board"})),
    ] {
        let result = call(&key, "/mcp", message);
        let body: Value = serde_json::from_str(&result.body).unwrap();
        assert_eq!(body["result"]["isError"], false, "{body}");
    }
    let wrong = call(
        &key,
        "/mcp",
        rpc(
            "all_api_read",
            json!({"query":"mutation { markAllNotificationsRead }"}),
        ),
    );
    assert!(wrong.body.contains("INVALID_ARGUMENTS") && wrong.body.contains("isError"));
    let manage = call(
        &key,
        "/graphql",
        json!({"query":"mutation($input:String!){ accountDirectory(input:$input) }","variables":{"input":serde_json::to_string(&DirectoryRequest{query:Default::default(),action:Some(DirectoryAction::ApiKey{operation:Reveal,revision:1})}).unwrap()}}),
    );
    assert!(manage.body.contains("errors") && !manage.body.contains(&key));
    db.execute("UPDATE accounts SET role='guest' WHERE id=$1", &[&viewer])
        .unwrap();
    let denied = call(
        &key,
        "/graphql",
        json!({"query":"query { ...hidden } fragment hidden on Query { alias: myWork { __typename } }"}),
    );
    assert_eq!(denied.status, 403);
    assert_eq!(
        named(&key, "get_user_context", json!({}))["navigation"]["me"]["role"],
        "Guest"
    );
    db.execute("UPDATE accounts SET role='viewer' WHERE id=$1", &[&viewer])
        .unwrap();
    let next = keys(&v, Regenerate, 1).key.unwrap().secret.unwrap();
    assert_eq!(call(&key, "/mcp", context.clone()).status, 401);
    assert_eq!(call(&key, "/v2", monday.clone()).status, 401);
    assert_eq!(use_key(&key).status, 401);
    assert_eq!(use_key(&next).status, 200);
    assert!(keys(&v, Revoke, 2).key.unwrap().prefix.is_none());
    assert_eq!(use_key(&next).status, 401);
    assert_eq!(call(&next, "/mcp", context).status, 401);
    assert_eq!(call(&next, "/v2", monday).status, 401);
    assert!(keys(&v, Reveal, 3).error.is_some());
    assert!(keys(&a, Status, 0).key.unwrap().prefix.is_none());
    assert_ne!(owner, member);
    use boardcraft_client::PersonalEdit;
    let baseline = m.personal_settings(None).unwrap();
    assert!(
        baseline
            .time_zones
            .contains(&"Australia/Brisbane".to_string())
    );
    let dates = PersonalEdit::AddTimeOff {
        expected_revision: baseline.revision,
        id: Uuid::new_v4(),
        start_date: "2026-12-18".into(),
        end_date: "2026-12-21".into(),
    };
    let away = m.personal_settings(Some(dates.clone())).unwrap();
    assert_eq!(away.schedule.time_off[0].days, 2);
    assert_eq!(
        m.personal_settings(Some(dates)).unwrap().revision,
        away.revision
    );
    let mut s = away.working_status.clone();
    s.kind = "OUT_OF_OFFICE".into();
    s.disable_notifications_while_away = true;
    assert!(
        m.personal_settings(Some(PersonalEdit::WorkingStatus {
            expected_revision: baseline.revision,
            working_status: s.clone()
        }))
        .is_err()
    );
    let quiet = m
        .personal_settings(Some(PersonalEdit::WorkingStatus {
            expected_revision: away.revision,
            working_status: s,
        }))
        .unwrap();
    assert_eq!(quiet.effective_working_status, "OUT_OF_OFFICE");
    let mut switches = quiet.notification_channels.clone();
    switches.reaction_email = true;
    let channels = |notification_channels| PersonalEdit::Channels {
        expected_revision: quiet.revision,
        email: None,
        notification_channels,
        notification_preferences: quiet.notification_preferences.clone(),
    };
    assert!(
        m.personal_settings(Some(channels(switches.clone())))
            .is_err()
    );
    switches.reaction_email = false;
    switches.assignment_in_app = false;
    let saved = m.personal_settings(Some(channels(switches))).unwrap();
    assert!(!saved.notification_channels.assignment_in_app);
    let person = m
        .personal_settings(Some(PersonalEdit::Profile {
            expected_revision: saved.revision,
            name: "Local alias".into(),
            email: None,
            profile: saved.profile,
        }))
        .unwrap();
    assert_eq!(person.name, "Local alias");
    let mut regional_preferences = person.regional_preferences;
    regional_preferences.time_format = "TWELVE_HOUR".into();
    regional_preferences.date_format = "MONTH_FIRST".into();
    regional_preferences.week_start = "SUNDAY".into();
    let regional = m
        .personal_settings(Some(PersonalEdit::Regional {
            expected_revision: person.revision,
            regional_preferences: regional_preferences.clone(),
        }))
        .unwrap();
    assert_eq!(regional.regional_preferences, regional_preferences);
    let projection = db
        .query_one(
            "SELECT date_format, time_format FROM personal_users WHERE id=$1",
            &[&member],
        )
        .unwrap();
    assert_eq!(projection.get::<_, String>(0), "month_first");
    assert_eq!(projection.get::<_, String>(1), "twelve_hour");
    assert_eq!(
        db.query_one("SELECT username FROM accounts WHERE id=$1", &[&member])
            .unwrap()
            .get::<_, String>(0),
        "member"
    );
    let failed = Uuid::new_v4();
    db.execute("INSERT INTO notification_deliveries(id,board_id,item_id,recipient_id,kind,title,message,state,automatic_attempts,idempotency_key,error)
        VALUES($1,$2,$3,$4,'reply','Reply','Test','failed',5,'test:retry','Offline')",&[&failed,&board.as_uuid(),&source_item,&member]).unwrap();
    let deliveries = "{notificationDeliveries(failedOnly:true){deliveries{id state error automaticAttempts emailStatus} hasMore}}";
    assert!(graph(member_session.encoded(), deliveries)["errors"].is_array());
    let page = graph(session.encoded(), deliveries);
    assert_eq!(
        page["data"]["notificationDeliveries"]["deliveries"][0]["id"],
        failed.to_string(),
        "{page}"
    );
    let retry = format!(
        r#"mutation{{retryNotification(id:"{failed}"){{state manualRetries automaticAttempts error}}}}"#
    );
    assert!(graph(member_session.encoded(), &retry)["errors"].is_array());
    let retried = graph(session.encoded(), &retry);
    assert_eq!(
        retried["data"]["retryNotification"],
        json!({"state":"PENDING","manualRetries":1,"automaticAttempts":0,"error":null}),
        "{retried}"
    );
    assert!(graph(session.encoded(), &retry)["errors"].is_array());
}

#[test]
fn first_install_retries_atomically_and_consumes_the_link_once() {
    let schema = fixture::Schema::new();
    let config = &schema.config;
    let mut db = config.connect(postgres::NoTls).unwrap();
    assert_eq!(
        Host::initialize(config, |_| Err("delivery failed".into())).unwrap_err(),
        "delivery failed"
    );
    assert!(db.query("SELECT id FROM accounts UNION ALL SELECT id FROM boards UNION ALL SELECT id FROM workspaces",&[]).unwrap().is_empty());
    let mut temporary = String::new();
    Host::initialize(config, |secret| {
        temporary = secret.to_owned();
        Ok(())
    })
    .unwrap();
    assert_eq!(temporary.len(), 32);
    let host = Host::start_web_api(config, BoardId::new(Uuid::new_v4()).unwrap()).unwrap();
    let origin = format!("http://127.0.0.1:{}", host.port);
    let submit = |token: &str, password: &str, source: &str| {
        send(host.port, "POST", "/web/api/session/setup",
            &[("Origin", source), ("Boardcraft-Web", "login")],
            &json!({"name":"Alice","email":"alice@example.test","workspace":"Testing","token":token,"password":password}).to_string())
    };
    let chosen = "eight888";
    assert_eq!(submit(&temporary, chosen, "http://other.test").status, 403);
    assert_eq!(submit(&temporary, "short", &origin).status, 400);
    db.batch_execute("UPDATE boardcraft_installation SET setup_expires=now()-interval '1 second'")
        .unwrap();
    assert_eq!(submit(&temporary, chosen, &origin).status, 401);
    assert!(db.query("SELECT id FROM accounts", &[]).unwrap().is_empty());
    let fresh = Host::random_password().unwrap();
    assert!(Host::authorize_setup(config, &Host::setup_digest(&fresh), || Ok(())).unwrap());
    let response = submit(&fresh, chosen, &origin);
    assert_eq!(response.status, 200);
    assert_eq!(submit(&fresh, chosen, &origin).status, 401);
    let (_, welcome): (String, Uuid) = serde_json::from_str(&response.body).unwrap();
    let owner: Uuid = db
        .query_one(
            "SELECT id FROM accounts WHERE username='Alice' AND role='owner'",
            &[],
        )
        .unwrap()
        .get(0);
    let board = BoardId::new(
        db.query_one(
            "SELECT board_id FROM board_policies WHERE name='Welcome to Boardcraft'",
            &[],
        )
        .unwrap()
        .get(0),
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert_eq!(welcome, board.as_uuid());
    let catalog = boardcraft_board::views::read_catalog(&mut tx, board, owner).unwrap();
    assert_eq!(catalog.views.len(), 8);
    for view in catalog.views {
        assert!(view.issues.is_empty(), "{}: {:?}", view.name, view.issues);
    }
    let columns = store::read_columns(&mut tx, board).unwrap();
    assert_eq!(columns.columns.len(), 35);
    assert!(columns.hidden_columns.is_empty());
    assert!(columns.cells.iter().any(|cell|matches!(&cell.value,store::CellValue::Formula(f) if f.number_text.as_deref()==Some("60"))));
    tx.commit().unwrap();
    let token = boardcraft_account::sign_in(config, "Alice", chosen).unwrap();
    drop(host);
    let mut tx = db.transaction().unwrap();
    boardcraft_account::reset_owner(&mut tx, "Alice", &temporary).unwrap();
    tx.commit().unwrap();
    assert!(boardcraft_account::resolve(config, &token).is_err());
    assert!(boardcraft_account::sign_in(config, "Alice", chosen).is_err());
    assert!(
        boardcraft_account::sign_in_with_replacement(config, "Alice", &temporary, None)
            .unwrap()
            .is_none()
    );
    db.batch_execute("UPDATE board_policies SET active=false,name='Archived sample'")
        .unwrap();
    Host::initialize(config, |_| panic!("reissued credentials")).unwrap();
    assert!(
        db.query(
            "SELECT 1 FROM board_policies WHERE active OR name <> 'Archived sample'",
            &[]
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn upgrade_without_boards_or_active_owners_never_provisions() {
    let schema = fixture::Schema::new();
    Host::migrate(&schema.config).unwrap();
    let mut db = schema.config.connect(postgres::NoTls).unwrap();
    fixture::seed_account_on(&mut db, "former-owner", "old password", Role::Owner);
    db.execute("UPDATE accounts SET active=false", &[]).unwrap();
    Host::initialize(&schema.config, |_| panic!("created a new owner")).unwrap();
    assert!(db.query("SELECT id FROM accounts WHERE active UNION ALL SELECT id FROM boards UNION ALL SELECT id FROM workspaces",&[]).unwrap().is_empty());
}
