use crate::{
    create::{Case, rejected},
    lifecycle,
    reorder_state::Snapshot,
    selection::{HIDDEN, SELECTED, SIBLING},
};
use boardcraft_board::{BoardId, store};
use serde_json::{Value, json};
use uuid::Uuid;

fn owner() -> Case {
    let c = Case::new();
    c.f.connect()
        .execute("UPDATE accounts SET role='owner' WHERE id=$1", &[&c.member])
        .unwrap();
    lifecycle::seed_group_recovery(&c.f, c.member);
    c
}
fn board() -> String {
    format!("/web/api/navigation/boards/{SELECTED}")
}
fn path(id: &str, action: &str) -> String {
    format!("{}/groups/{id}/{action}", board())
}
fn get(c: &Case, suffix: &str) -> Value {
    let r = c.request(
        Some(&c.pair),
        "GET",
        &format!("{}{suffix}", board()),
        &Value::Null,
    );
    assert_eq!(r.status, 200);
    serde_json::from_str(&r.body).unwrap()
}
fn check(c: &Case, s: &Snapshot, joined: bool, live: bool) {
    assert_eq!(&Snapshot::read(&c.f), s);
    c.catalog.check_grants(&c.f, joined);
    assert_eq!(c.session.present(&c.f), live);
}

pub fn access() {
    let c = owner();
    let mut db = c.f.connect();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'g-90','Other',0,false)",&[&SIBLING]).unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active,deleted) VALUES($1,'gone','Old',3,false,true)",&[&SELECTED]).unwrap();
    let s = Snapshot::read(&c.f);
    let draft = json!({"board_revision":2});
    let endpoints = [
        ("GET", format!("{}/archive", board())),
        ("POST", path("g-90", "archive")),
        ("POST", path("g-30", "restore")),
    ];
    let denied = |code, joined, live| {
        for (m, p) in &endpoints {
            rejected(c.request(Some(&c.pair), m, p, &draft), code);
            check(&c, &s, joined, live);
        }
    };
    for (m, p) in &endpoints {
        rejected(c.request(None, m, p, &draft), 401);
        check(&c, &s, true, true);
        rejected(
            c.request(
                Some(&c.pair),
                m,
                &p.replace(&SELECTED.to_string(), &HIDDEN.to_string()),
                &draft,
            ),
            403,
        );
        check(&c, &s, true, true);
        rejected(
            c.request(Some(&c.pair), m, &p.replace("/web/api", ""), &draft),
            403,
        );
        check(&c, &s, true, true);
    }
    c.catalog.membership(&c.f, false);
    denied(403, false, true);
    c.catalog.membership(&c.f, true);
    for sql in [
        "UPDATE board_policies SET active=$2 WHERE board_id=$1",
        "UPDATE workspaces SET active=$2 WHERE id=(SELECT workspace_id FROM board_policies WHERE board_id=$1)",
    ] {
        db.execute(sql, &[&SELECTED, &false]).unwrap();
        denied(403, true, true);
        db.execute(sql, &[&SELECTED, &true]).unwrap();
    }
    for (id, action, code) in [
        ("g-70", "archive", 404),
        ("absent", "restore", 404),
        ("g-90", "restore", 422),
        ("g-30", "archive", 422),
        ("gone", "archive", 422),
    ] {
        rejected(
            c.request(Some(&c.pair), "POST", &path(id, action), &draft),
            code,
        );
        check(&c, &s, true, true);
    }
    db.execute(
        "UPDATE board_policies SET creator_id=$1 WHERE board_id=$2",
        &[&c.member, &SELECTED],
    )
    .unwrap();
    for role in ["member", "viewer"] {
        db.execute(
            "UPDATE accounts SET role=$2 WHERE id=$1",
            &[&c.member, &role],
        )
        .unwrap();
        let p = get(&c, "/archive");
        assert_eq!(p["can_manage"], false);
        assert_eq!(p["groups"][0]["id"], "g-30");
        check(&c, &s, true, true);
        for (m, path) in &endpoints[1..] {
            rejected(c.request(Some(&c.pair), m, path, &draft), 403);
            check(&c, &s, true, true);
        }
    }
    c.session.revoke(&c.f);
    denied(401, true, false);
}

pub fn round_trip() {
    let c = owner();
    let mut db = c.f.connect();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active,deleted) VALUES($1,'gone','Old',3,false,true),($2,'g-90','Other',0,true,false)",&[&SELECTED,&SIBLING]).unwrap();
    let mut s = Snapshot::read(&c.f);
    // Remove precisely the v9 additions, leaving populated v8 tables and the live session.
    db.batch_execute("DROP INDEX archived_groups_by_position; ALTER TABLE board_groups DROP COLUMN revision; DELETE FROM boardcraft_migrations WHERE version=9").unwrap();
    for _ in 0..2 {
        store::migrate(&mut c.f.connect()).unwrap();
        check(&c, &s, true, true);
    }
    let post = |id, action, b| {
        c.request(
            Some(&c.pair),
            "POST",
            &path(id, action),
            &json!({"board_revision":b}),
        )
    };
    let rival = boardcraft_server::Host::start_web_api(
        &c.f.schema.config,
        BoardId::new(c.f.board).unwrap(),
    )
    .unwrap();
    let pair = crate::create::login(rival.port, "reader", &c.password);
    let barrier = std::sync::Barrier::new(2);
    let mut codes = std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            barrier.wait();
            Case::request_at(
                rival.port,
                Some(&pair),
                "POST",
                &path("g-90", "archive"),
                &json!({"board_revision":2}),
            )
            .status
        });
        barrier.wait();
        [post("g-90", "archive", 2).status, worker.join().unwrap()]
    });
    codes.sort();
    assert_eq!(codes, [200, 409]);
    s = s.group_transition(&c.f, "g-90", false);
    check(&c, &s, true, true);
    rejected(post("g-90", "archive", 2), 409);
    check(&c, &s, true, true);
    let grid = |expected: &[(&str, &[u128])]| {
        let b = BoardId::new(SELECTED).unwrap();
        let groups = store::load_groups(&mut c.f.connect(), b).ok().unwrap();
        assert_eq!(groups.len(), expected.len());
        for (g, (id, ids)) in groups.iter().zip(expected) {
            assert_eq!(g.id, *id);
            assert_eq!(
                g.items
                    .iter()
                    .map(|i| i.id.as_uuid().as_u128())
                    .collect::<Vec<_>>(),
                *ids
            );
        }
        assert_eq!(
            store::load_items(&mut c.f.connect(), b)
                .unwrap()
                .unwrap()
                .iter()
                .map(|i| i.id.as_uuid().as_u128())
                .collect::<Vec<_>>(),
            expected
                .iter()
                .flat_map(|(_, ids)| ids.iter().copied())
                .collect::<Vec<_>>()
        );
    };
    grid(&[("g-20", &[59]), ("g-10", &[])]);
    let p = get(&c, "/archive");
    assert_eq!(p["total"], 6);
    assert!(
        p["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["restorable"] == false)
    );
    for (suffix, draft, code) in [
        (
            "/items/move-selection".into(),
            json!({"operation_id":Uuid::new_v4(),"board_revision":3,"group_id":"g-90","items":[{"id":Uuid::from_u128(59),"revision":1}]}),
            422,
        ),
        (
            format!("/items/{}/restore", Uuid::from_u128(67)),
            json!({"operation_id":Uuid::new_v4(),"board_revision":3,"item_revision":2}),
            404,
        ),
    ] {
        rejected(
            c.request(
                Some(&c.pair),
                "POST",
                &format!("{}{suffix}", board()),
                &draft,
            ),
            code,
        );
        check(&c, &s, true, true);
    }
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) SELECT $1,'extra-'||n,'Empty',4,true FROM generate_series(1,498)n", &[&SELECTED]).unwrap();
    let full = Snapshot::read(&c.f);
    rejected(post("g-90", "restore", 3), 413);
    check(&c, &full, true, true);
    db.execute(
        "DELETE FROM board_groups WHERE board_id=$1 AND id LIKE 'extra-%'",
        &[&SELECTED],
    )
    .unwrap();
    check(&c, &s, true, true);
    assert_eq!(post("g-90", "restore", 3).status, 200);
    s = s.group_transition(&c.f, "g-90", true);
    check(&c, &s, true, true);
    grid(&[("g-20", &[59]), ("g-90", &[73, 61, 77]), ("g-10", &[])]);
    assert_eq!(post("g-10", "archive", 4).status, 200);
    s = s.group_transition(&c.f, "g-10", false);
    check(&c, &s, true, true);
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) SELECT $1,'extra-'||lpad(n::text,3,'0'),'Empty',1,false FROM generate_series(1,100)n", &[&SELECTED]).unwrap();
    s = Snapshot::read(&c.f);
    let first = get(&c, "/archive");
    let groups = first["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 100);
    assert_eq!(groups[0]["id"], "g-30");
    for (n, g) in groups.iter().enumerate().skip(1) {
        assert_eq!(g["id"], format!("extra-{n:03}"));
    }
    assert_eq!(first["next_group_offset"], 100);
    check(&c, &s, true, true);
    let last = get(&c, "/archive/groups/5/100");
    assert_eq!(last["groups"].as_array().unwrap().len(), 2);
    assert_eq!(last["groups"][0]["id"], "extra-100");
    assert_eq!(last["groups"][1]["id"], "g-10");
    assert_eq!(last["next_group_offset"], Value::Null);
    assert_eq!(last["items"], first["items"]);
    assert_eq!(last["total"], 2);
    check(&c, &s, true, true);
    assert_eq!(post("g-10", "restore", 5).status, 200);
    s = s.group_transition(&c.f, "g-10", true);
    check(&c, &s, true, true);
    rejected(
        c.request(
            Some(&c.pair),
            "GET",
            &format!("{}/archive/groups/5/100", board()),
            &Value::Null,
        ),
        409,
    );
    check(&c, &s, true, true);
}

pub fn large_board_recovery() {
    use boardcraft_client::{Credentials, EditClient, RecoveryRequest, TableCommand};

    let c = owner();
    let filler: Vec<_> = (1000..1600).map(Uuid::from_u128).collect();
    c.f.connect()
        .execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position)
             SELECT id,$1,'g-20','Other item',n+99 FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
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
    let structure = |revision| {
        let read = native.read_main_table_structure(SELECTED).unwrap();
        assert!(read.is_structure());
        assert_eq!(read.revision(), revision);
        read.groups()
            .iter()
            .map(|group| (group.id().to_owned(), group.item_count()))
            .collect::<Vec<_>>()
    };
    let groups = structure(2);
    assert_eq!(
        groups,
        [("g-20".into(), 601), ("g-90".into(), 3), ("g-10".into(), 0)]
    );
    let tail = |revision| {
        let window = native.read_main_table_window(SELECTED, 600, 4).unwrap();
        assert_eq!(window.board_revision, revision);
        window.items
    };
    let before = tail(2);
    assert_eq!(
        before
            .iter()
            .map(|item| item.id.as_u128())
            .collect::<Vec<_>>(),
        [1599, 73, 61, 77]
    );
    let baseline = Snapshot::read(&c.f);
    native
        .submit_table(
            SELECTED,
            TableCommand::Group {
                id: "g-90".into(),
                board_revision: 2,
                restore: false,
                delete: false,
                move_items_to_group_id: None,
            },
        )
        .unwrap();
    let archived = baseline.group_transition(&c.f, "g-90", false);
    assert_eq!(structure(3), [groups[0].clone(), groups[2].clone()]);
    assert_eq!(tail(3), before[..1]);
    let recovery = native
        .read_recovery(SELECTED, RecoveryRequest::default())
        .unwrap();
    assert_eq!(recovery.revision(), 3);
    assert!(recovery.groups().iter().any(|group| group.id() == "g-90"));
    assert!(
        recovery
            .items()
            .iter()
            .any(|item| item.id() == Uuid::from_u128(73) && !item.is_restorable())
    );

    let restore = TableCommand::Group {
        id: "g-90".into(),
        board_revision: recovery.revision(),
        restore: true,
        delete: false,
        move_items_to_group_id: None,
    };
    let restore_in_browser = || {
        c.request(
            Some(&c.pair),
            restore.method(),
            &format!("{}{}", board(), restore.path()),
            &restore.body(),
        )
    };
    let result = restore_in_browser();
    assert_eq!(result.status, 200);
    restore
        .acknowledge(SELECTED, &serde_json::from_str(&result.body).unwrap())
        .unwrap();
    let restored = archived.group_transition(&c.f, "g-90", true);
    assert_eq!(structure(4), groups);
    assert_eq!(tail(4), before);
    rejected(restore_in_browser(), 409);
    assert_eq!(Snapshot::read(&c.f), restored);

    for (trash, id) in [(false, 67), (true, 68)] {
        let page = native
            .read_recovery(
                SELECTED,
                RecoveryRequest {
                    trash,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(page.groups().iter().all(|group| group.id() != "g-90"));
        assert!(
            page.items()
                .iter()
                .any(|item| item.id() == Uuid::from_u128(id) && item.is_restorable())
        );
    }
}
