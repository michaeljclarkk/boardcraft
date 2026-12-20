use crate::{
    create::{Case, login, rejected},
    group_edit::{self, FAULT, STORED},
    reorder_state::Snapshot,
    selection::{HIDDEN, SELECTED, SIBLING},
};
use boardcraft_board::{BoardId, store};
use boardcraft_server::Host;
use serde_json::{Value, json};

pub(super) fn owner() -> Case {
    let c = Case::new();
    group_edit::seed(&c.f);
    c.f.connect()
        .execute("UPDATE accounts SET role='owner' WHERE id=$1", &[&c.member])
        .unwrap();
    c
}
fn path(id: &str) -> String {
    format!("/web/api/navigation/boards/{SELECTED}/groups/{id}")
}
fn draft(board: i64, group: i64, name: &str, colour: &str) -> Value {
    json!({"board_revision":board,"group_revision":group,"name":name,"colour":colour})
}
fn check(c: &Case, s: &Snapshot, joined: bool, live: bool) {
    assert_eq!(&Snapshot::read(&c.f), s);
    c.catalog.check_grants(&c.f, joined);
    assert_eq!(c.session.present(&c.f), live);
}
pub fn access() {
    let c = owner();
    let mut db = c.f.connect();
    let p = path("g-z");
    let d = draft(7, 1, "Updated", STORED);
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active,deleted) VALUES($1,'deleted','Work',9,false,true)",&[&SELECTED]).unwrap();
    let s = Snapshot::read(&c.f);
    let put = || c.request(Some(&c.pair), "PUT", &p, &d);
    rejected(c.request(None, "PUT", &p, &d), 401);
    for (method, path, status) in [
        ("POST", p.clone(), 404),
        ("PUT", p.replace("/web/api", ""), 403),
        (
            "PUT",
            p.replace(&SELECTED.to_string(), &HIDDEN.to_string()),
            403,
        ),
        ("PUT", path("g-peer"), 404),
        ("PUT", path("absent"), 404),
        ("PUT", path("g-hidden"), 404),
        ("PUT", path("deleted"), 404),
    ] {
        rejected(c.request(Some(&c.pair), method, &path, &d), status);
    }
    deny_without_owner_grants(&c, &s, put);
}

pub(super) fn deny_without_owner_grants(
    c: &Case,
    s: &Snapshot,
    submit: impl Fn() -> crate::browser_transport::Reply,
) {
    let mut db = c.f.connect();
    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1 AND account_id=$2",
        &[&SELECTED, &c.member],
    )
    .unwrap();
    rejected(submit(), 403);
    db.execute(
        "INSERT INTO board_subscribers VALUES($1,$2)",
        &[&SELECTED, &c.member],
    )
    .unwrap();
    c.catalog.membership(&c.f, false);
    rejected(submit(), 403);
    check(c, s, false, true);
    c.catalog.membership(&c.f, true);
    for sql in [
        "UPDATE board_policies SET active=$2 WHERE board_id=$1",
        "UPDATE workspaces SET active=$2 WHERE id=(SELECT workspace_id FROM board_policies WHERE board_id=$1)",
    ] {
        db.execute(sql, &[&SELECTED, &false]).unwrap();
        rejected(submit(), 403);
        db.execute(sql, &[&SELECTED, &true]).unwrap();
    }
    db.execute(
        "UPDATE board_policies SET creator_id=$2 WHERE board_id=$1",
        &[&SELECTED, &c.member],
    )
    .unwrap();
    for role in ["member", "viewer"] {
        db.execute(
            "UPDATE accounts SET role=$2 WHERE id=$1",
            &[&c.member, &role],
        )
        .unwrap();
        rejected(submit(), 403);
        check(c, s, true, true);
    }
    c.session.revoke(&c.f);
    rejected(submit(), 401);
    check(c, s, true, false);
}

pub fn edits() {
    let c = owner();
    let mut db = c.f.connect();
    let p = path("g-z");
    let put = |d: &Value| c.request(Some(&c.pair), "PUT", &p, d);
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'g-z','Work',3,true)",
        &[&SIBLING],
    )
    .unwrap();
    let old = Snapshot::read(&c.f);
    let d = draft(7, 1, "Work", STORED);
    let name = "😀".repeat(80);
    for (key, value, code) in [
        ("board_revision", json!(0), 422),
        ("group_revision", json!(0), 422),
        ("board_revision", json!(6), 409),
        ("group_revision", json!(2), 409),
        ("name", json!("  "), 422),
        ("name", json!(format!("{name}a")), 422),
        ("colour", json!("#12345z"), 422),
        ("colour", json!("#12345"), 422),
        ("colour", json!("123456"), 422),
        ("position", json!(3), 400),
    ] {
        let mut bad = d.clone();
        bad[key] = value;
        rejected(put(&bad), code);
        check(&c, &old, true, true);
    }
    assert_eq!(put(&d).status, 200);
    let s = old.edited_group(&c.f, "g-z", "Work", STORED);
    rejected(put(&d), 409);
    let a = draft(8, 2, &format!(" {name} "), "#AbcDEF");
    let b = draft(8, 2, "Peer", "#00c875");
    db.batch_execute(FAULT).unwrap();
    rejected(put(&a), 500);
    check(&c, &s, true, true);
    db.batch_execute("DROP TRIGGER refuse_edit ON board_groups")
        .unwrap();
    let rival = Host::start_web_api(&c.f.schema.config, BoardId::new(c.f.board).unwrap()).unwrap();
    let pair = login(rival.port, "reader", &c.password);
    let barrier = std::sync::Barrier::new(2);
    let codes = std::thread::scope(|scope| {
        let t = scope.spawn(|| {
            barrier.wait();
            Case::request_at(rival.port, Some(&pair), "PUT", &p, &a).status
        });
        barrier.wait();
        [put(&b).status, t.join().unwrap()]
    });
    let winner = match codes {
        [200, 409] => &b,
        [409, 200] => &a,
        _ => panic!("unexpected edit statuses {codes:?}"),
    };
    let s = s.edited_group(
        &c.f,
        "g-z",
        winner["name"].as_str().unwrap().trim(),
        winner["colour"].as_str().unwrap(),
    );
    rejected(put(winner), 409);
    check(&c, &s, true, true);
    let max = draft(9, 3, &format!(" {name} "), "#AbcDEF");
    assert_eq!(put(&max).status, 200);
    s.edited_group(&c.f, "g-z", &name, "#AbcDEF");
    let board = BoardId::new(SELECTED).unwrap();
    let (rev, groups) = store::load_group_snapshot(&mut c.f.connect(), board)
        .ok()
        .unwrap();
    assert_eq!(rev, 10);
    assert_eq!(
        groups
            .iter()
            .map(|g| (g.id.as_str(), g.revision))
            .collect::<Vec<_>>(),
        [("g-old", 1), ("g-z", 4), ("g-end", 1)]
    );
    assert_eq!(groups[1].name, name);
    assert_eq!(groups[1].colour, "#AbcDEF");
    let ids = |rows: Vec<store::StoredItem>| {
        rows.into_iter()
            .map(|r| r.id.as_uuid().as_u128())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        groups.into_iter().map(|g| ids(g.items)).collect::<Vec<_>>(),
        [vec![59], vec![61, 63], vec![]]
    );
    assert_eq!(
        ids(store::load_items(&mut c.f.connect(), board)
            .unwrap()
            .unwrap()),
        [59, 61, 63]
    );
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'main','Items',0,true)",&[&SELECTED]).unwrap();
    let s = Snapshot::read(&c.f);
    assert_eq!(
        c.request(
            Some(&c.pair),
            "PUT",
            &path("main"),
            &draft(10, 1, "Main", STORED)
        )
        .status,
        200
    );
    s.edited_group(&c.f, "main", "Main", STORED);
}

pub fn large_board() {
    use boardcraft_client::{
        CellEdit, CellValue, Credentials, EditClient, GroupFields, MainTableGroup, TableCommand,
        TableWindow, gql,
    };
    use uuid::Uuid;

    let c = owner();
    let mut db = c.f.connect();
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-old','Other item',n FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &filler],
    )
    .unwrap();
    let notes = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position)
         VALUES($1,$2,'Notes','text',2)",
        &[&notes, &SELECTED],
    )
    .unwrap();
    let native = EditClient::sign_in(
        c.host.port,
        Credentials {
            new_password: None,
            identifier: "reader".into(),
            password: c.password.clone(),
        },
    )
    .unwrap();
    let cell = native
        .save_cell(
            SELECTED,
            notes,
            Uuid::from_u128(61),
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("Keep this note".into())),
            },
        )
        .unwrap();
    let start = native.read_main_table_structure(SELECTED).unwrap();
    let before = native.read_main_table_window(SELECTED, 499, 5).unwrap();
    assert_eq!(start.groups()[0].item_count(), 502);
    assert_eq!(start.groups()[1].id(), "g-z");
    assert_eq!(before.items.len(), 5);
    assert!(before.columns.cells.contains(&cell));
    let snapshot = Snapshot::read(&c.f);
    let browser_draft = |board_revision, group_revision| TableCommand::GroupFields {
        id: "g-z".into(),
        revision: Some(group_revision),
        board_revision,
        name: "Reviewed work".into(),
        colour: "#00c875".into(),
    };
    let browser_edit = |command: &TableCommand| {
        let route = format!("/web/api/navigation/boards/{SELECTED}{}", command.path());
        c.request(Some(&c.pair), command.method(), &route, &command.body())
    };
    native
        .edit_main_table_group(
            SELECTED,
            "g-z",
            start.groups()[1].revision(),
            &GroupFields::new(start.revision(), "Native work", "#a25ddc"),
        )
        .unwrap();
    let saved = snapshot.edited_group(&c.f, "g-z", "Native work", "#a25ddc");
    rejected(
        browser_edit(&browser_draft(
            start.revision(),
            start.groups()[1].revision(),
        )),
        409,
    );
    assert_eq!(Snapshot::read(&c.f), saved);

    let browser_read = |suffix: &str| {
        let route = format!("/web/api/navigation/boards/{SELECTED}/main-table/{suffix}");
        let reply = c.request(Some(&c.pair), "GET", &route, &Value::Null);
        assert_eq!(reply.status, 200);
        reply.body
    };
    let structure = gql::translate(
        "GET",
        &format!("/navigation/boards/{SELECTED}/main-table/structure"),
        None,
    )
    .unwrap();
    let reply = c.request(
        Some(&c.pair),
        "POST",
        "/web/api/graphql",
        &json!({"query": structure.document, "variables": structure.variables}),
    );
    assert_eq!(reply.status, 200);
    let (groups, meta): (Vec<MainTableGroup>, _) =
        gql::decode(&structure, &serde_json::from_str(&reply.body).unwrap()).unwrap();
    assert_eq!(
        groups
            .iter()
            .map(|group| (group.id(), group.item_count()))
            .collect::<Vec<_>>(),
        [("g-old", 502), ("g-z", 2), ("g-end", 0)]
    );
    assert_eq!(groups[1].name(), "Native work");
    assert_eq!(groups[1].colour(), "#a25ddc");
    assert_eq!(groups[1].revision(), start.groups()[1].revision() + 1);
    let reviewed: TableWindow = serde_json::from_str(&browser_read("window/499/5")).unwrap();
    let reviewed = reviewed.checked(499, 5).unwrap();
    assert_eq!(reviewed.board_revision, start.revision() + 1);
    assert_eq!(meta.board_revision, Some(reviewed.board_revision));
    assert_eq!(reviewed.items, before.items);
    assert!(reviewed.columns.cells.contains(&cell));
    let retry = browser_draft(reviewed.board_revision, groups[1].revision());
    let reply = browser_edit(&retry);
    assert_eq!(reply.status, 200);
    retry
        .acknowledge(SELECTED, &serde_json::from_str(&reply.body).unwrap())
        .unwrap();
    saved.edited_group(&c.f, "g-z", "Reviewed work", "#00c875");

    let read = native.read_main_table_structure(SELECTED).unwrap();
    assert_eq!(read.revision(), start.revision() + 2);
    assert_eq!(read.view_revision(), start.view_revision());
    assert_eq!(read.groups()[1].revision(), groups[1].revision() + 1);
    assert_eq!(read.groups()[1].name(), "Reviewed work");
    assert_eq!(read.groups()[1].colour(), "#00c875");
    let tail = native.read_main_table_window(SELECTED, 499, 5).unwrap();
    assert_eq!(tail.items, before.items);
    assert!(tail.columns.cells.contains(&cell));
}
