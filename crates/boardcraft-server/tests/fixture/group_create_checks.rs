use crate::{
    create::{Case, login, rejected},
    group_create::{self, BLUE, FAULT, GREEN},
    reorder_state::Snapshot,
    selection::{HIDDEN, SELECTED, SIBLING},
};
use boardcraft_board::{BoardId, store};
use boardcraft_server::Host;
use serde_json::{Value, json};
use uuid::Uuid;

fn owner() -> Case {
    let c = Case::new();
    group_create::seed(&c.f);
    c.f.connect()
        .execute("UPDATE accounts SET role='owner' WHERE id=$1", &[&c.member])
        .unwrap();
    c
}
fn path(board: Uuid) -> String {
    format!("/web/api/navigation/boards/{board}/groups")
}
fn draft() -> Value {
    json!({"id":format!("g-{}",Uuid::new_v4()),"name":"New group","colour":BLUE,"board_revision":1})
}
fn post(c: &Case, d: &Value) -> crate::browser_transport::Reply {
    c.request(Some(&c.pair), "POST", &path(SELECTED), d)
}
fn check(c: &Case, s: &Snapshot, joined: bool, live: bool) {
    assert_eq!(&Snapshot::read(&c.f), s);
    c.catalog.check_grants(&c.f, joined);
    assert_eq!(c.session.present(&c.f), live);
}

pub fn access() {
    let c = owner();
    let d = draft();
    let p = path(SELECTED);
    let mut db = c.f.connect();
    let s = Snapshot::read(&c.f);
    rejected(c.request(None, "POST", &p, &d), 401);
    rejected(c.request(Some(&c.pair), "POST", &path(HIDDEN), &d), 403);
    rejected(
        c.request(Some(&c.pair), "POST", &p.replace("/web/api", ""), &d),
        403,
    );
    rejected(c.request(Some(&c.pair), "PUT", &p, &d), 404);
    rejected(post(&c, &json!({"id":"bad"})), 400);
    check(&c, &s, true, true);
    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1 AND account_id=$2",
        &[&SELECTED, &c.member],
    )
    .unwrap();
    rejected(post(&c, &d), 403);
    assert_eq!(Snapshot::read(&c.f), s);
    db.execute(
        "INSERT INTO board_subscribers VALUES($1,$2)",
        &[&SELECTED, &c.member],
    )
    .unwrap();
    assert_eq!(post(&c, &d).status, 200);
    let s = s.created_group(&c.f, d["id"].as_str().unwrap(), "New group", BLUE, 3);
    c.catalog.membership(&c.f, false);
    rejected(post(&c, &d), 403);
    check(&c, &s, false, true);
    c.catalog.membership(&c.f, true);
    for sql in [
        "UPDATE board_policies SET active=$2 WHERE board_id=$1",
        "UPDATE workspaces SET active=$2 WHERE id=(SELECT workspace_id FROM board_policies WHERE board_id=$1)",
    ] {
        db.execute(sql, &[&SELECTED, &false]).unwrap();
        rejected(post(&c, &d), 403);
        check(&c, &s, true, true);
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
        rejected(post(&c, &d), 403);
        rejected(post(&c, &draft()), 403);
        check(&c, &s, true, true);
    }
    c.session.revoke(&c.f);
    rejected(post(&c, &d), 401);
    check(&c, &s, true, false);
}

pub fn round_trip() {
    let c = owner();
    let mut db = c.f.connect();
    let old = Snapshot::read(&c.f);
    db.batch_execute("ALTER TABLE board_groups DROP COLUMN colour; DELETE FROM boardcraft_migrations WHERE version=10").unwrap();
    for _ in 0..2 {
        store::migrate(&mut c.f.connect()).unwrap();
        check(&c, &old, true, true);
    }
    let mut a = draft();
    let mut b = draft();
    let name = "😀".repeat(80);
    a["name"] = json!(format!(" {name} "));
    b["name"] = a["name"].clone();
    for (key, bad) in [
        ("name", json!("   ")),
        ("name", json!(format!("{name}a"))),
        ("colour", json!("#12345z")),
        ("colour", json!("#12345")),
        ("colour", json!("123456")),
        ("id", json!("not-a-group")),
    ] {
        let mut bad_draft = a.clone();
        bad_draft[key] = bad;
        rejected(post(&c, &bad_draft), 422);
        check(&c, &old, true, true);
    }
    // A matching key on the sibling cannot acknowledge a stale request here.
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,$2,'Foreign',2,true)",
        &[&SIBLING, &a["id"].as_str().unwrap()],
    )
    .unwrap();
    let s = Snapshot::read(&c.f);
    let mut stale = a.clone();
    stale["board_revision"] = json!(2);
    rejected(post(&c, &stale), 409);
    check(&c, &s, true, true);
    let rival = Host::start_web_api(&c.f.schema.config, BoardId::new(c.f.board).unwrap()).unwrap();
    let pair = login(rival.port, "reader", &c.password);
    let barrier = std::sync::Barrier::new(2);
    let codes = std::thread::scope(|scope| {
        let t = scope.spawn(|| {
            barrier.wait();
            Case::request_at(rival.port, Some(&pair), "POST", &path(SELECTED), &b).status
        });
        barrier.wait();
        [post(&c, &a).status, t.join().unwrap()]
    });
    let mut winner = match codes {
        [200, 409] => a,
        [409, 200] => b,
        _ => panic!("unexpected race statuses {codes:?}"),
    };
    let id = winner["id"].as_str().unwrap().to_owned();
    let s = s.created_group(&c.f, &id, &name, BLUE, 3);
    assert_eq!(post(&c, &winner).status, 200);
    winner["name"] = json!("Different");
    winner["colour"] = json!(GREEN);
    assert_eq!(post(&c, &winner).status, 200);
    let created = db.query(
        "SELECT actor_id,target_name FROM board_structure_activity WHERE board_id=$1 AND description='Created group'",
        &[&SELECTED],
    ).unwrap();
    assert_eq!(created.len(), 1, "Replays must not record another creation");
    assert_eq!(created[0].get::<_, Uuid>(0), c.member);
    assert_eq!(created[0].get::<_, String>(1), name);
    check(&c, &s, true, true);
    let board = BoardId::new(SELECTED).unwrap();
    let (rev, groups) = store::load_group_snapshot(&mut c.f.connect(), board)
        .ok()
        .unwrap();
    assert_eq!(rev, 2);
    assert_eq!(
        groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["g-old", &id, "g-z", "g-end"]
    );
    assert!(groups[1].items.is_empty());
    assert_eq!(groups[1].name, name);
    assert_eq!(groups[1].colour, BLUE);
    let flat = store::load_items(&mut c.f.connect(), board)
        .unwrap()
        .unwrap();
    assert_eq!(
        flat.iter()
            .map(|r| r.id.as_uuid().as_u128())
            .collect::<Vec<_>>(),
        [59, 61]
    );
    let mut next = draft();
    next["board_revision"] = json!(2);
    db.batch_execute(FAULT).unwrap();
    rejected(post(&c, &next), 500);
    check(&c, &s, true, true);
    db.batch_execute("DROP TRIGGER refuse_group ON board_groups")
        .unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) SELECT $1,'empty-'||n,'Empty',7,true FROM generate_series(1,496)n",&[&SELECTED]).unwrap();
    let full = Snapshot::read(&c.f);
    rejected(post(&c, &next), 413);
    check(&c, &full, true, true);
}

pub fn large_board() {
    use boardcraft_client::{Credentials, EditClient, TableCommand};

    let c = owner();
    let mut db = c.f.connect();
    db.execute(
        "UPDATE board_groups SET position=CASE id WHEN 'g-z' THEN 1 ELSE 2 END
         WHERE board_id=$1 AND id IN ('g-z','g-end')",
        &[&SELECTED],
    )
    .unwrap();
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-old','Other item',n FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &filler],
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
    let baseline = native
        .read_main_table_structure(SELECTED)
        .unwrap()
        .revision();
    let before = Snapshot::read(&c.f);
    let id = format!("g-{}", Uuid::new_v4());
    let name = "Planificación • 準備";
    let command = |name: &str, colour: &str| TableCommand::GroupFields {
        id: id.clone(),
        revision: None,
        board_revision: baseline,
        name: name.into(),
        colour: colour.into(),
    };
    let browser = |command: &TableCommand| {
        let result = c.request(
            Some(&c.pair),
            command.method(),
            &format!("/web/api/navigation/boards/{SELECTED}{}", command.path()),
            &command.body(),
        );
        assert_eq!(result.status, 200);
        command
            .acknowledge(SELECTED, &serde_json::from_str(&result.body).unwrap())
            .unwrap();
    };
    browser(&command(&format!(" {name} "), GREEN));
    let created = before.created_group(&c.f, &id, name, GREEN, 3);

    let retry = command("Different", BLUE);
    native.submit_table(SELECTED, retry.clone()).unwrap();
    browser(&retry);
    check(&c, &created, true, true);

    let read = native.read_main_table_structure(SELECTED).unwrap();
    assert!(read.is_structure());
    assert_eq!(read.revision(), baseline + 1);
    assert_eq!(
        read.groups().iter().map(|g| g.id()).collect::<Vec<_>>(),
        ["g-old", "g-z", "g-end", id.as_str()]
    );
    assert_eq!(read.groups()[0].item_count(), filler.len() + 1);
    let group = &read.groups()[3];
    assert_eq!(group.name(), name);
    assert_eq!(group.colour(), GREEN);
    assert_eq!(group.item_count(), 0);
    assert!(group.items().is_empty());
}
