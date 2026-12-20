use crate::{
    create::{Case, login, rejected},
    group_edit::FAULT,
    group_edit_checks::{deny_without_owner_grants, owner},
    reorder_state::Snapshot,
    selection::{HIDDEN, SELECTED, SIBLING},
};
use boardcraft_board::BoardId;
use boardcraft_server::Host;
use serde_json::{Value, json};

fn path() -> String {
    format!("/web/api/navigation/boards/{SELECTED}/group-order")
}
fn order(revision: i64, ids: &[&str]) -> Value {
    json!({"board_revision":revision,"group_ids":ids})
}
const ABC: [&str; 3] = ["g-old", "g-z", "g-end"];

pub fn access() {
    let c = owner();
    let p = path();
    let d = order(7, &ABC);
    rejected(c.request(None, "POST", &p, &d), 401);
    for (method, route, status) in [
        ("PUT", p.clone(), 404),
        ("POST", p.replace("/navigation/boards", "/boards"), 404),
        ("POST", p.replace("/web/api", ""), 403),
        (
            "POST",
            p.replace(&SELECTED.to_string(), &HIDDEN.to_string()),
            403,
        ),
    ] {
        rejected(c.request(Some(&c.pair), method, &route, &d), status);
    }
    let snapshot = Snapshot::read(&c.f);
    deny_without_owner_grants(&c, &snapshot, || c.request(Some(&c.pair), "POST", &p, &d));
}

pub fn permutations() {
    let c = owner();
    let mut db = c.f.connect();
    let p = path();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'g-z','Work',9,true)",
        &[&SIBLING],
    )
    .unwrap();
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active,deleted) VALUES($1,'gone','Work',9,false,true)",&[&SELECTED]).unwrap();
    let mut s = Snapshot::read(&c.f);
    let post = |d: &Value| c.request(Some(&c.pair), "POST", &p, d);
    for (d, status) in [
        (json!({"board_revision":7}), 400),
        (json!({"board_revision":7,"group_ids":"Work"}), 400),
        (
            json!({"board_revision":7,"group_ids":ABC,"group_revision":1}),
            400,
        ),
        (order(0, &ABC), 422),
        (order(6, &ABC), 409),
        (order(7, &ABC[..2]), 409),
        (order(7, &["g-z", "g-z", "g-end"]), 409),
        (order(7, &vec!["g-z"; 501]), 413),
    ] {
        rejected(post(&d), status);
    }
    for id in ["g-hidden", "gone", "g-peer", "unknown"] {
        rejected(post(&order(7, &["g-old", "g-z", id])), 409);
    }
    assert_eq!(Snapshot::read(&c.f), s);
    db.execute("INSERT INTO board_groups(board_id,id,name,position,active) SELECT $1,'extra-'||n,'Work',n,true FROM generate_series(1,498) n",&[&SELECTED]).unwrap();
    let large = Snapshot::read(&c.f);
    rejected(post(&order(7, &ABC)), 413);
    assert_eq!(Snapshot::read(&c.f), large);
    db.execute(
        "DELETE FROM board_groups WHERE board_id=$1 AND id LIKE 'extra-%'",
        &[&SELECTED],
    )
    .unwrap();
    assert_eq!(post(&order(7, &ABC)).status, 200);
    s = s.reordered_groups(&c.f, &ABC);
    let a = ["g-z", "g-old", "g-end"];
    let b = ["g-old", "g-end", "g-z"];
    db.batch_execute(FAULT).unwrap();
    rejected(post(&order(8, &a)), 500);
    assert_eq!(Snapshot::read(&c.f), s);
    db.batch_execute("DROP TRIGGER refuse_edit ON board_groups")
        .unwrap();
    let peer = Host::start_web_api(&c.f.schema.config, BoardId::new(c.f.board).unwrap()).unwrap();
    let pair = login(peer.port, "reader", &c.password);
    let barrier = std::sync::Barrier::new(2);
    let statuses = std::thread::scope(|scope| {
        let other = scope.spawn(|| {
            barrier.wait();
            Case::request_at(peer.port, Some(&pair), "POST", &p, &order(8, &a)).status
        });
        barrier.wait();
        [post(&order(8, &b)).status, other.join().unwrap()]
    });
    let winner = match statuses {
        [200, 409] => b,
        [409, 200] => a,
        _ => panic!("unexpected race: {statuses:?}"),
    };
    s = s.reordered_groups(&c.f, &winner);
    rejected(post(&order(8, &winner)), 409);
    assert_eq!(Snapshot::read(&c.f), s);
}

pub fn large_board() {
    use boardcraft_client::{
        CellEdit, CellValue, Credentials, EditClient, EditError, MainTableGroup, TableCommand,
        TableWindow,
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
    let noted_item = Uuid::from_u128(61);
    let saved_cell = native
        .save_cell(
            SELECTED,
            notes,
            noted_item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("Keep this note".into())),
            },
        )
        .unwrap();
    let start = native.read_main_table_structure(SELECTED).unwrap();
    let baseline = start.revision();
    assert_eq!(start.groups()[0].item_count(), 502);
    assert_eq!(start.groups()[1].item_count(), 2);
    let rows = || -> String {
        c.f.connect()
            .query_one(
                "SELECT jsonb_agg(to_jsonb(i) ORDER BY i.id)::text
                 FROM board_items i WHERE board_id=$1",
                &[&SELECTED],
            )
            .unwrap()
            .get(0)
    };
    let items_before = rows();
    let snapshot = Snapshot::read(&c.f);
    let browser_order = |command: &TableCommand| {
        c.request(Some(&c.pair), command.method(), &path(), &command.body())
    };
    let reordered = [ABC[1], ABC[0], ABC[2]];
    let reorder = TableCommand::GroupOrder {
        board_revision: baseline,
        ids: reordered.map(String::from).to_vec(),
    };
    rejected(
        browser_order(&TableCommand::GroupOrder {
            board_revision: baseline,
            ids: [ABC[1], ABC[1], ABC[2]].map(String::from).to_vec(),
        }),
        409,
    );
    assert_eq!(Snapshot::read(&c.f), snapshot);

    let reply = browser_order(&reorder);
    assert_eq!(reply.status, 200);
    reorder
        .acknowledge(SELECTED, &serde_json::from_str(&reply.body).unwrap())
        .unwrap();
    let check_group_rows = |ids: [&str; 3], revision| {
        let groups: Vec<_> =
            c.f.connect()
                .query(
                    "SELECT id,position,revision FROM board_groups
                     WHERE board_id=$1 AND active AND NOT deleted ORDER BY position,id",
                    &[&SELECTED],
                )
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row.get::<_, String>(0),
                        row.get::<_, i64>(1),
                        row.get::<_, i64>(2),
                    )
                })
                .collect();
        assert_eq!(
            groups,
            [
                (ids[0].to_owned(), 0, revision),
                (ids[1].to_owned(), 1, revision),
                (ids[2].to_owned(), 2, revision),
            ]
        );
        assert_eq!(rows(), items_before);
    };
    check_group_rows(reordered, 2);
    let after_browser = Snapshot::read(&c.f);
    let original = ABC.map(String::from);
    assert_eq!(
        native.reorder_main_table_groups(SELECTED, baseline, &original),
        Err(EditError::Conflict)
    );
    assert_eq!(Snapshot::read(&c.f), after_browser);

    let read = native.read_main_table_structure(SELECTED).unwrap();
    assert!(read.is_structure());
    assert_eq!(read.revision(), baseline + 1);
    assert_eq!(
        read.groups()
            .iter()
            .map(|group| (group.id(), group.item_count()))
            .collect::<Vec<_>>(),
        [(ABC[1], 2), (ABC[0], 502), (ABC[2], 0)]
    );
    let head = native.read_main_table_window(SELECTED, 0, 3).unwrap();
    assert_eq!(head.board_revision, baseline + 1);
    assert_eq!(
        head.items
            .iter()
            .map(|item| item.id.as_u128())
            .collect::<Vec<_>>(),
        [61, 63, 59]
    );
    assert!(head.columns.cells.contains(&saved_cell));

    native
        .reorder_main_table_groups(SELECTED, baseline + 1, &original)
        .unwrap();
    check_group_rows(ABC, 3);
    let browser_read = |suffix: &str| {
        let route = format!("/web/api/navigation/boards/{SELECTED}/main-table/{suffix}");
        let reply = c.request(Some(&c.pair), "GET", &route, &Value::Null);
        assert_eq!(reply.status, 200);
        reply.body
    };
    let structure: Vec<MainTableGroup> = serde_json::from_str(&browser_read("structure")).unwrap();
    assert_eq!(
        structure.iter().map(|group| group.id()).collect::<Vec<_>>(),
        ABC
    );
    let tail: TableWindow = serde_json::from_str(&browser_read("window/499/5")).unwrap();
    let tail = tail.checked(499, 5).unwrap();
    assert_eq!(tail.board_revision, baseline + 2);
    assert_eq!(
        tail.items
            .iter()
            .map(|item| item.id.as_u128())
            .collect::<Vec<_>>(),
        [1498, 1499, 1500, 61, 63]
    );
    assert!(tail.columns.cells.contains(&saved_cell));
}
