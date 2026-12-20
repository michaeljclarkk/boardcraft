#[path = "fixture/browser_transport.rs"]
mod browser_transport;
#[path = "fixture/status_labels.rs"]
mod status_labels;

#[test]
fn connection_text_conversion_preserves_notes_matches_and_manual_clears() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, ConnectionConfig, CreateColumn, EditClient, EditError,
        SaveBoardConnections,
    };
    use selection::{SELECTED, SIBLING, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    selection::seed_groups(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let mut db = f.connect();
    db.execute(
        "UPDATE accounts SET role='owner' WHERE username='reader'",
        &[],
    )
    .unwrap();
    for (id, name) in [
        (9981, "North"),
        (9982, "East, West"),
        (9983, "South"),
        (9984, "South"),
    ] {
        db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'g-70',$3,20)", &[&Uuid::from_u128(id), &SIBLING, &name]).unwrap();
    }
    let column = Uuid::new_v4();
    let mut input = CreateColumn {
        id: column,
        board_revision: c.read_columns(SELECTED).unwrap().board_revision,
        column_revision: 0,
        title: "Retained match".into(),
        kind: ColumnKind::Text,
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
    let text = c.create_column(SELECTED, &input).unwrap();
    let source = [
        (61, " north, East, West "),
        (73, "North, South"),
        (59, "North, Missing"),
    ];
    for (item, text) in source {
        c.save_cell(
            SELECTED,
            column,
            Uuid::from_u128(item),
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some(text.into())),
            },
        )
        .unwrap();
    }
    let before = c.read_columns(SELECTED).unwrap();
    let item = Uuid::from_u128(61);
    let history = c.item_activity(SELECTED, item).unwrap();
    // A dependent automation is disabled atomically with conversion; unrelated rules remain enabled.
    let dependent = Uuid::new_v4();
    let unrelated = Uuid::new_v4();
    for (id, resource) in [(dependent, column.to_string()), (unrelated, "Name".into())] {
        let definition = serde_json::json!({"trigger":{"kind":"column_changed","column_id":resource},"actions":[],"conditions":[]}).to_string();
        db.execute("INSERT INTO automations(id,board_id,name,trigger,action,enabled,created_by,definition) VALUES($1,$2,'Conversion check','When column changes','notify',true,$3,$4::text::jsonb)", &[&id, &SELECTED, &before.actor_id, &definition]).unwrap();
    }
    input.board_revision = before.board_revision;
    input.column_revision = text
        .columns
        .iter()
        .find(|col| col.id == column)
        .unwrap()
        .revision;
    input.kind = ColumnKind::ConnectBoards;
    input.connection_config = Some(ConnectionConfig::new(vec![SIBLING], true));
    assert_eq!(
        c.create_column(SELECTED, &input),
        Err(EditError::ConnectionTextConfirmation)
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), before);
    assert!(
        db.query_one("SELECT enabled FROM automations WHERE id=$1", &[&dependent])
            .unwrap()
            .get::<_, bool>(0)
    );

    // Browser save reaches the same validation through its existing authenticated route.
    let password = Uuid::new_v4().to_string();
    let browser_actor = f.seed_account(
        "conversion-browser",
        &password,
        boardcraft_account::Role::Owner,
    );
    db.execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1", &[&SELECTED, &browser_actor]).unwrap();
    for board in [SELECTED, SIBLING] {
        db.execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&board, &browser_actor],
        )
        .unwrap();
    }
    let web = boardcraft_server::Host::start_web_api(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let login = browser_transport::send(
        web.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &serde_json::json!({"identifier":"conversion-browser","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap().split(';').next().unwrap().to_owned();
    let fields = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie.as_str()),
        ("Boardcraft-Web", binding.as_str()),
    ];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let reply = browser_transport::send(
        web.port,
        "POST",
        &path,
        &authority,
        &fields,
        &serde_json::to_string(&input).unwrap(),
    );
    assert_eq!(reply.status, 422);
    assert_eq!(
        EditError::from_validation_body(&reply.body),
        EditError::ConnectionTextConfirmation
    );
    input.preserve_text_on_connect = true;
    let reply = browser_transport::send(
        web.port,
        "POST",
        &path,
        &authority,
        &fields,
        &serde_json::to_string(&input).unwrap(),
    );
    assert_eq!(reply.status, 200);
    let accepted = c.read_columns(SELECTED).unwrap();
    assert_eq!(accepted.board_revision, before.board_revision + 1);
    assert_eq!(
        accepted
            .columns
            .iter()
            .find(|col| col.id == column)
            .unwrap()
            .revision,
        input.column_revision + 1
    );
    for (id, original) in source {
        let cell = c
            .connection_cell(SELECTED, column, Uuid::from_u128(id))
            .unwrap();
        assert_eq!(cell.original_text.as_deref(), Some(original));
        assert_eq!(cell.total_count, if id == 61 { 2 } else { 0 });
        assert_eq!(cell.item_revision, if id == 61 { 3 } else { 2 });
        assert!(accepted.cells.iter().any(|grid| grid.column_id == column
            && grid.item_id == Uuid::from_u128(id)
            && grid.value == CellValue::ConnectBoards(cell.clone())));
    }
    let rule = db
        .query_one(
            "SELECT enabled,revision,dependency_issue FROM automations WHERE id=$1",
            &[&dependent],
        )
        .unwrap();
    assert!(!rule.get::<_, bool>(0));
    assert_eq!(rule.get::<_, i32>(1), 2);
    assert_eq!(
        rule.get::<_, String>(2),
        "Column converted to Connect boards. Existing text is retained; review this automation before enabling."
    );
    assert!(
        db.query_one("SELECT enabled FROM automations WHERE id=$1", &[&unrelated])
            .unwrap()
            .get::<_, bool>(0)
    );
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let cleared = c
        .save_connections(
            SELECTED,
            column,
            item,
            &SaveBoardConnections::new(3, input.column_revision + 1, Vec::new()),
        )
        .unwrap();
    assert_eq!((cleared.item_revision, cleared.total_count), (4, 0));
    input.board_revision = accepted.board_revision;
    input.column_revision += 1;
    // A previously incomplete note may gain a unique match on a later settings save.
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'g-70','Missing',21)", &[&Uuid::from_u128(9985), &SIBLING]).unwrap();
    c.create_column(SELECTED, &input).unwrap();
    let after = c.connection_cell(SELECTED, column, item).unwrap();
    assert_eq!(
        (
            after.item_revision,
            after.total_count,
            after.original_text.as_deref()
        ),
        (4, 0, Some(" north, East, West "))
    );
    assert_eq!(c.create_column(SELECTED, &input), Err(EditError::Conflict));
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let newly_matched = c
        .connection_cell(SELECTED, column, Uuid::from_u128(59))
        .unwrap();
    assert_eq!(
        (newly_matched.item_revision, newly_matched.total_count),
        (3, 2)
    );
    let preview = c.connection_preview(SELECTED, item).unwrap();
    assert!(preview.columns.cells.iter().any(|cell| cell.column_id == column
        && matches!(&cell.value, CellValue::ConnectBoards(value) if value.original_text == after.original_text && value.total_count == 0)));
    let stored = db
        .query_one(
            "SELECT kind,text_value,revision FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&column, &item],
        )
        .unwrap();
    assert_eq!(
        (
            stored.get::<_, &str>(0),
            stored.get::<_, &str>(1),
            stored.get::<_, i64>(2)
        ),
        ("connect_boards", " north, East, West ", 2)
    );
}

#[test]
fn connection_preview_native_browser_read_only_fields_full_links_and_current_access() {
    use boardcraft_account::Role;
    use boardcraft_client::{CellValue, ConnectionPreview, EditClient, EditError};
    use selection::{HIDDEN, SELECTED, SIBLING, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    selection::seed_groups(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let item = Uuid::from_u128(62);
    let links = Uuid::from_u128(9901);
    let text = Uuid::from_u128(9902);
    let hidden_column = Uuid::from_u128(9903);
    let private_link = Uuid::from_u128(9904);
    let visible_links: Vec<_> = (0..8).map(|n| Uuid::from_u128(9910 + n)).collect();
    let status = c.read_status(SIBLING).unwrap().column_id;
    let mut db = f.connect();
    db.execute(
        "UPDATE accounts SET role='viewer' WHERE username='reader'",
        &[],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET name='Target board policy' WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    db.execute("UPDATE board_groups SET name='Target group',colour='#123aBc' WHERE board_id=$1 AND id='g-70'", &[&SIBLING]).unwrap();
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,connected_board_ids) VALUES($1,$2,'Related','connect_boards',3,$3)", &[&SIBLING, &links, &vec![SELECTED, HIDDEN]]).unwrap();
    db.execute(
        "INSERT INTO board_columns(board_id,id,title,kind,position) VALUES($1,$2,'Notes','text',2)",
        &[&SIBLING, &text],
    )
    .unwrap();
    db.execute("INSERT INTO board_columns(board_id,id,title,kind,position,state) VALUES($1,$2,'Hidden notes','text',4,1)", &[&SIBLING, &hidden_column]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,text_value,revision) VALUES($1,$2,$3,'text','Typed target notes',1)", &[&SIBLING, &text, &item]).unwrap();
    db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,value,revision) VALUES($1,$2,$3,'status','done',1)", &[&SIBLING, &status, &item]).unwrap();
    db.execute("UPDATE status_labels SET label='Reviewed target',color='#456789' WHERE column_id=$1 AND key='done'", &[&status]).unwrap();
    for target in &visible_links {
        db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'g-90','Linked target',10)", &[target, &SELECTED]).unwrap();
        db.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)", &[&SIBLING, &links, &item, target]).unwrap();
    }
    db.execute("INSERT INTO board_items(id,board_id,group_id,title,position) VALUES($1,$2,'main','Secret linked title',0)", &[&private_link, &HIDDEN]).unwrap();
    db.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id) VALUES($1,$2,$3,$4)", &[&SIBLING, &links, &item, &private_link]).unwrap();
    // An unrelated account must never be sent as part of the board people list.
    let outsider = f.seed_account(
        "preview-outsider",
        &Uuid::new_v4().to_string(),
        Role::Member,
    );
    let preview = c.connection_preview(SIBLING, item).unwrap();
    assert_eq!(
        (
            &*preview.board_name,
            &*preview.item_name,
            &*preview.group_id,
            &*preview.group_name,
            &*preview.group_color
        ),
        (
            "Target board policy",
            "Outline",
            "g-70",
            "Target group",
            "#123aBc"
        )
    );
    assert!(!preview.columns.can_manage);
    assert!(preview.columns.hidden_columns.is_empty());
    assert!(
        !preview
            .columns
            .columns
            .iter()
            .any(|column| column.id == hidden_column)
    );
    assert!(
        preview
            .columns
            .cells
            .iter()
            .all(|cell| cell.item_id == item)
    );
    assert!(
        preview
            .columns
            .cells
            .iter()
            .any(|cell| cell.column_id == text
                && cell.value == CellValue::Text(Some("Typed target notes".into())))
    );
    let CellValue::ConnectBoards(connected) = &preview
        .columns
        .cells
        .iter()
        .find(|cell| cell.column_id == links)
        .unwrap()
        .value
    else {
        panic!("typed Connect boards value")
    };
    assert_eq!(connected.links.len(), 9); // Never the grid's five-chip summary.
    assert_eq!(connected.total_count, 9);
    assert!(!connected.has_more);
    assert!(
        connected
            .links
            .iter()
            .any(|link| link.item_id == private_link
                && !link.available
                && link.item_name == "Unavailable item")
    );
    assert_eq!(preview.status_labels.len(), 1);
    assert!(
        preview.status_labels[0]
            .choices
            .iter()
            .any(|choice| choice.key == "done"
                && choice.label == "Reviewed target"
                && choice.color == "#456789")
    );
    assert!(
        preview
            .people
            .iter()
            .any(|person| person.username == "reader")
    );
    assert!(!preview.people.iter().any(|person| person.id == outsider));
    assert_eq!(
        c.connection_preview(SELECTED, item),
        Err(EditError::Missing)
    );
    assert_eq!(
        c.connection_preview(HIDDEN, private_link),
        Err(EditError::PermissionDenied)
    );

    let password = Uuid::new_v4().to_string();
    let browser_actor = f.seed_account("preview-browser", &password, Role::Viewer);
    db.execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1", &[&SIBLING, &browser_actor]).unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&SIBLING, &browser_actor],
    )
    .unwrap();
    let web = boardcraft_server::Host::start_web_api(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let login = browser_transport::send(
        web.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &serde_json::json!({"identifier":"preview-browser","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap().split(';').next().unwrap().to_owned();
    let fields = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie.as_str()),
        ("Boardcraft-Web", binding.as_str()),
    ];
    let path = format!("/web/api/navigation/connections/{SIBLING}/preview/{item}");
    let reply = browser_transport::send(web.port, "GET", &path, &authority, &fields, "");
    assert_eq!(reply.status, 200);
    let browser: ConnectionPreview = serde_json::from_str(&reply.body).unwrap();
    let browser = browser.checked(SIBLING, item).unwrap();
    assert_eq!(browser.columns.actor_id, browser_actor);
    assert_eq!(browser.board_name, preview.board_name);
    assert_eq!(
        browser
            .columns
            .cells
            .iter()
            .find(|cell| cell.column_id == text),
        preview
            .columns
            .cells
            .iter()
            .find(|cell| cell.column_id == text)
    );
    assert!(!reply.body.contains("Secret linked title"));
    assert!(!reply.body.contains("preview-outsider"));
    // Unknown query keys and GET bodies are not part of the typed GraphQL
    // operation; preview reads are addressed by board and item only.
    for change in [
        "UPDATE board_items SET state=1 WHERE id=$1",
        "UPDATE board_groups SET active=false WHERE board_id=(SELECT board_id FROM board_items WHERE id=$1) AND id='g-70'",
    ] {
        db.execute(change, &[&item]).unwrap();
        assert_eq!(c.connection_preview(SIBLING, item), Err(EditError::Missing));
        assert_eq!(
            browser_transport::send(web.port, "GET", &path, &authority, &fields, "").status,
            404
        );
        db.execute("UPDATE board_items SET state=0 WHERE id=$1", &[&item])
            .unwrap();
        db.execute(
            "UPDATE board_groups SET active=true WHERE board_id=$1 AND id='g-70'",
            &[&SIBLING],
        )
        .unwrap();
    }
    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    assert_eq!(
        c.connection_preview(SIBLING, item),
        Err(EditError::PermissionDenied)
    );
    let denied = browser_transport::send(web.port, "GET", &path, &authority, &fields, "");
    assert_eq!(denied.status, 403);
    assert!(!denied.body.contains("Outline"));
    assert!(!denied.body.contains("Target board policy"));
}

#[test]
fn connections_http_board_search_pages_beyond_navigation_cap_and_checks_bounds() {
    use boardcraft_client::EditClient;
    use selection::{HIDDEN, SELECTED, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let ids: Vec<_> = (1..=2005).map(|n| Uuid::from_u128(50_000 + n)).collect();
    let mut db = f.connect();
    let mut tx = db.transaction().unwrap();
    tx.execute("INSERT INTO boards(id) SELECT unnest($1::uuid[])", &[&ids])
        .unwrap();
    tx.execute("INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) SELECT targets.id,w.workspace_id,'Connection page',0,'shareable',a.id,true FROM unnest($1::uuid[]) targets(id) CROSS JOIN (SELECT workspace_id FROM board_policies WHERE board_id=$2) w CROSS JOIN (SELECT id FROM accounts WHERE username='reader') a", &[&ids, &SELECTED]).unwrap();
    tx.execute(
        "UPDATE board_policies SET name='Connection page' WHERE board_id=$1",
        &[&HIDDEN],
    )
    .unwrap();
    tx.commit().unwrap();
    let first = c
        .connection_boards(SELECTED, " Connection page ", 0)
        .unwrap();
    assert_eq!(first.items.len(), 50);
    assert!(first.has_more);
    assert_eq!(
        first.items.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        ids[..50]
    );
    let last = c
        .connection_boards(SELECTED, "Connection page", 2000)
        .unwrap();
    assert!(!last.has_more);
    assert_eq!(
        last.items.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        ids[2000..]
    );
    assert!(
        c.connection_boards(SELECTED, "%_", 0)
            .unwrap()
            .items
            .is_empty()
    );
    let authority = format!("127.0.0.1:{}", s.host.port);
    let bearer = format!("Bearer {}", s.token.encoded());
    for (suffix, status) in [("offset=100001", 422), ("offset=-1", 422)] {
        let reply = browser_transport::send(
            s.host.port,
            "GET",
            &format!("/navigation/connections/{SELECTED}/boards?{suffix}"),
            &authority,
            &[("Authorization", &bearer)],
            "",
        );
        assert_eq!(reply.status, status, "{suffix}");
    }
    // Malformed URL query keys are not part of the GraphQL operation contract:
    // callers supply typed variables instead.
    let search = boardcraft_client::encode_query(&"😀".repeat(121));
    let reply = browser_transport::send(
        s.host.port,
        "GET",
        &format!("/navigation/connections/{SELECTED}/boards?search={search}"),
        &authority,
        &[("Authorization", &bearer)],
        "",
    );
    assert_eq!(reply.status, 422);
}

#[test]
fn connections_http_native_browser_visibility_conflicts_and_retained_removal() {
    use boardcraft_client::{
        CellValue, ColumnKind, ConnectionCell, ConnectionConfig, ConnectionItemPage, CreateColumn,
        EditClient, EditError, SaveBoardConnections,
    };
    use selection::{HIDDEN, SELECTED, SIBLING, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let mut db = f.connect();
    db.execute(
        "UPDATE accounts SET role='owner' WHERE username='reader'",
        &[],
    )
    .unwrap();
    let column = Uuid::from_u128(9801);
    let item = Uuid::from_u128(61);
    let target = Uuid::from_u128(62);
    let initial = c.read_columns(SELECTED).unwrap();
    let mut create = CreateColumn {
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Connect boards".into(),
        kind: ColumnKind::ConnectBoards,
        position: 1,
        width: 180,
        preserve_text_on_connect: false,
        connection_config: Some(ConnectionConfig::new(vec![SIBLING], true)),
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let table = c.create_column(SELECTED, &create).unwrap();
    let definition = table
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert_eq!(definition.connected_boards[0].id, SIBLING);
    let boards = c.connection_boards(SELECTED, "", 0).unwrap();
    assert!(boards.items.iter().any(|entry| entry.id == SIBLING));
    assert!(!boards.items.iter().any(|entry| entry.id == HIDDEN));
    let items = c
        .connection_items(SELECTED, column, SIBLING, "Outline", 0)
        .unwrap();
    assert_eq!(
        items.items.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        [target]
    );
    assert_eq!(
        c.connection_items(SELECTED, column, SELECTED, "", 0),
        Err(EditError::InvalidDraft)
    );
    let empty = c.connection_cell(SELECTED, column, item).unwrap();
    let save = SaveBoardConnections::new(empty.item_revision, empty.column_revision, vec![target]);
    let accepted = c.save_connections(SELECTED, column, item, &save).unwrap();
    assert_eq!(accepted.links[0].item_name, "Outline");
    assert_eq!(accepted.item_revision, empty.item_revision + 1);
    assert_eq!(
        c.save_connections(SELECTED, column, item, &save),
        Err(EditError::Conflict)
    );
    let unchanged = SaveBoardConnections::new(
        accepted.item_revision,
        accepted.column_revision,
        vec![target],
    );
    assert_eq!(
        c.save_connections(SELECTED, column, item, &unchanged)
            .unwrap(),
        accepted
    );

    // The browser uses the same authorized routes and the same response DTOs.
    let password = Uuid::new_v4().to_string();
    let browser_actor = f.seed_account(
        "connections-browser",
        &password,
        boardcraft_account::Role::Owner,
    );
    db.execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1", &[&SELECTED, &browser_actor]).unwrap();
    for board in [SELECTED, SIBLING] {
        db.execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&board, &browser_actor],
        )
        .unwrap();
    }
    let web = boardcraft_server::Host::start_web_api(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let login = browser_transport::send(
        web.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &serde_json::json!({"identifier":"connections-browser","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap().split(';').next().unwrap().to_owned();
    let fields = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie.as_str()),
        ("Boardcraft-Web", binding.as_str()),
    ];
    let path = format!("/web/api/navigation/connections/{SELECTED}/{column}/{item}");
    let read = browser_transport::send(web.port, "GET", &path, &authority, &fields, "");
    assert_eq!(read.status, 200);
    assert_eq!(
        serde_json::from_str::<ConnectionCell>(&read.body).unwrap(),
        accepted
    );
    let search = browser_transport::send(
        web.port,
        "GET",
        &format!(
            "/web/api/navigation/connections/{SELECTED}/{column}/items?target_board={SIBLING}&search=Outline&offset=0"
        ),
        &authority,
        &fields,
        "",
    );
    assert_eq!(search.status, 200);
    assert_eq!(
        serde_json::from_str::<ConnectionItemPage>(&search.body).unwrap(),
        items
    );
    // Duplicate URL query keys are not expressible through typed GraphQL
    // variables; the operation receives one search value.
    let save_web = browser_transport::send(
        web.port,
        "PUT",
        &path,
        &authority,
        &fields,
        &serde_json::to_string(&unchanged).unwrap(),
    );
    assert_eq!(save_web.status, 200);

    // Current role applies to every route, not just the opening table snapshot.
    db.execute(
        "UPDATE accounts SET role='viewer' WHERE username='reader'",
        &[],
    )
    .unwrap();
    assert_eq!(c.connection_cell(SELECTED, column, item).unwrap(), accepted);
    assert_eq!(
        c.save_connections(SELECTED, column, item, &unchanged),
        Err(EditError::PermissionDenied)
    );
    db.execute(
        "UPDATE accounts SET role='member' WHERE username='reader'",
        &[],
    )
    .unwrap();
    assert_eq!(
        c.save_connections(SELECTED, column, item, &unchanged)
            .unwrap(),
        accepted
    );
    assert_eq!(
        c.create_column(SELECTED, &create),
        Err(EditError::PermissionDenied)
    );
    db.execute(
        "UPDATE accounts SET role='owner' WHERE username='reader'",
        &[],
    )
    .unwrap();
    // Losing a target policy grant masks names in both cell and table snapshots.
    db.execute(
        "DELETE FROM board_subscribers WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    let masked = c.connection_cell(SELECTED, column, item).unwrap();
    assert!(!masked.links[0].available);
    assert_eq!(masked.links[0].item_name, "Unavailable item");
    let table = c.read_columns(SELECTED).unwrap();
    let cell = table
        .cells
        .iter()
        .find(|entry| entry.column_id == column && entry.item_id == item)
        .unwrap();
    assert!(matches!(&cell.value, CellValue::ConnectBoards(value) if value == &masked));
    let definition = table
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    assert!(definition.connected_boards.is_empty());
    assert_eq!(
        definition.connection_config.as_ref().unwrap().board_ids,
        [SIBLING]
    );
    assert_eq!(
        c.connection_items(SELECTED, column, SIBLING, "", 0),
        Err(EditError::PermissionDenied)
    );
    create.board_revision = table.board_revision;
    create.column_revision = definition.revision;
    assert_eq!(
        c.create_column(SELECTED, &create),
        Err(EditError::PermissionDenied)
    );
    let removed = c
        .save_connections(
            SELECTED,
            column,
            item,
            &SaveBoardConnections::new(masked.item_revision, masked.column_revision, vec![]),
        )
        .unwrap();
    assert!(removed.links.is_empty());
    assert_eq!(
        c.save_connections(
            SELECTED,
            column,
            item,
            &SaveBoardConnections::new(
                removed.item_revision,
                removed.column_revision,
                vec![target]
            )
        ),
        Err(EditError::InvalidDraft)
    );
    db.execute(
        "UPDATE board_policies SET active=false WHERE board_id=$1",
        &[&SELECTED],
    )
    .unwrap();
    assert_eq!(
        c.connection_cell(SELECTED, column, item),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn button_settings_native_browser_http_round_trip_and_validation() {
    use boardcraft_client::{
        ButtonColumnSettings, ColumnKind, ColumnTable, CreateColumn, EditClient,
    };
    use selection::{SELECTED, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let mut db = f.connect();
    db.execute(
        "UPDATE accounts SET role='owner' WHERE username='reader'",
        &[],
    )
    .unwrap();
    let column = Uuid::from_u128(9811);
    let initial = c.read_columns(SELECTED).unwrap();
    let create = CreateColumn {
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Button".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: Some(ButtonColumnSettings::new(
            "Native button".into(),
            "#00C875".into(),
        )),
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let created = c.create_column(SELECTED, &create).unwrap();
    assert_eq!(
        created
            .columns
            .iter()
            .find(|entry| entry.id == column)
            .unwrap()
            .button,
        create.button.clone()
    );

    let password = Uuid::new_v4().to_string();
    let browser_actor =
        f.seed_account("button-browser", &password, boardcraft_account::Role::Owner);
    db.execute(
        "INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1",
        &[&SELECTED, &browser_actor],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&SELECTED, &browser_actor],
    )
    .unwrap();
    let web = boardcraft_server::Host::start_web_api(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let login = browser_transport::send(
        web.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &serde_json::json!({"identifier":"button-browser","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.unwrap().split(';').next().unwrap().to_owned();
    let fields = [
        ("Origin", origin.as_str()),
        ("Cookie", cookie.as_str()),
        ("Boardcraft-Web", binding.as_str()),
    ];
    let current = c.read_columns(SELECTED).unwrap();
    let definition = current
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap();
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let mut update = CreateColumn {
        id: column,
        board_revision: current.board_revision,
        column_revision: definition.revision,
        title: "Button".into(),
        kind: ColumnKind::Button,
        position: 1,
        width: 160,
        connection_config: None,
        preserve_text_on_connect: false,
        button: Some(ButtonColumnSettings::new(
            "Browser button".into(),
            "#abcdef".into(),
        )),
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let reply = browser_transport::send(
        web.port,
        "POST",
        &path,
        &authority,
        &fields,
        &serde_json::to_string(&update).unwrap(),
    );
    assert_eq!(reply.status, 200);
    let browser_table: ColumnTable = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(
        browser_table
            .columns
            .iter()
            .find(|entry| entry.id == column)
            .unwrap()
            .button,
        update.button.clone()
    );
    assert_eq!(browser_table.clone().checked().unwrap(), browser_table);
    let native_after = c.read_columns(SELECTED).unwrap();
    assert_eq!(native_after.board_revision, browser_table.board_revision);
    assert_eq!(native_after.columns, browser_table.columns);
    assert_eq!(native_after.hidden_columns, browser_table.hidden_columns);
    assert_eq!(native_after.cells, browser_table.cells);

    update.board_revision = browser_table.board_revision;
    update.column_revision = browser_table
        .columns
        .iter()
        .find(|entry| entry.id == column)
        .unwrap()
        .revision;
    update.button = Some(ButtonColumnSettings::new(
        "Bad color".into(),
        "#12345".into(),
    ));
    let reply = browser_transport::send(
        web.port,
        "POST",
        &path,
        &authority,
        &fields,
        &serde_json::to_string(&update).unwrap(),
    );
    assert_eq!(reply.status, 422);
    let retained = c.read_columns(SELECTED).unwrap();
    assert_eq!(retained.board_revision, native_after.board_revision);
    assert_eq!(retained.columns, native_after.columns);
    assert_eq!(retained.hidden_columns, native_after.hidden_columns);
    assert_eq!(retained.cells, native_after.cells);

    // Identified presses use the same protected GraphQL operation on native
    // and browser transports, including the precise unconfigured rejection.
    use boardcraft_board::automation;
    use boardcraft_client::{ButtonOutcome, EditError};
    let item = Uuid::from_u128(61);
    let click = Uuid::new_v4();
    assert_eq!(
        c.run_button(SELECTED, column, item, click),
        Err(EditError::ButtonAutomationRequired)
    );
    let actor: Uuid = db
        .query_one("SELECT id FROM accounts WHERE username='reader'", &[])
        .unwrap()
        .get(0);
    let rule = automation::SaveInput {
        id: format!("custom-{}", Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Button click".into(),
        enabled: true,
        definition: automation::Definition {
            trigger: automation::Trigger {
                kind: automation::TriggerKind::ButtonClicked,
                column_id: Some(column.to_string()),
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
                person_ids: Vec::new(),
                days: 0,
                recipient: Some(automation::Recipient::Creator),
                title: Some("Button clicked".into()),
                message: Some("{item.name}".into()),
                date_basis: None,
            }],
        },
    };
    automation::save(&mut db, SELECTED, &rule, actor).unwrap();
    assert_eq!(
        c.run_button(SELECTED, column, item, click).unwrap(),
        ButtonOutcome::Succeeded
    );
    assert_eq!(
        c.run_button(SELECTED, column, item, click).unwrap(),
        ButtonOutcome::Succeeded
    );
    let run_path = format!("/web/api/navigation/columns/{SELECTED}/{column}/{item}/run");
    let body = serde_json::json!({"click_id":click}).to_string();
    for _ in 0..2 {
        let reply =
            browser_transport::send(web.port, "POST", &run_path, &authority, &fields, &body);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, "\"succeeded\"");
    }
    // Same click UUID from a different actor is a distinct intent; each actor's
    // repeated request creates exactly one receipt and one item revision.
    let revision: i64 = db
        .query_one("SELECT revision FROM board_items WHERE id=$1", &[&item])
        .unwrap()
        .get(0);
    assert_eq!(revision, 3);
    let runs: i64 = db
        .query_one(
            "SELECT count(*) FROM automation_runs WHERE board_id=$1 AND item_id=$2",
            &[&SELECTED, &item],
        )
        .unwrap()
        .get(0);
    assert_eq!(runs, 2);
    assert_eq!(
        c.run_button(SELECTED, column, item, Uuid::nil()),
        Err(EditError::InvalidDraft)
    );
    // Every replay still checks current authorization.
    db.execute("UPDATE accounts SET role='viewer' WHERE id=$1", &[&actor])
        .unwrap();
    assert_eq!(
        c.run_button(SELECTED, column, item, click),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn files_binary_roundtrip_is_board_scoped_owner_checked_and_browser_protected() {
    use boardcraft_client::{
        CellEdit, CellValue, EditClient, EditError, FilePage, RemoveColumnFile, UploadColumnFile,
    };
    use selection::{HIDDEN, SELECTED, SIBLING, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let column = Uuid::from_u128(9401);
    let sibling_column = Uuid::from_u128(9402);
    let item = Uuid::from_u128(61);
    let mut db = f.connect();
    for (board, column) in [(SELECTED, column), (SIBLING, sibling_column)] {
        db.execute("INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Files','files',1)",&[&column,&board]).unwrap();
    }
    let upload = UploadColumnFile::new(
        Uuid::from_u128(9403),
        "C:\\picked\\a+b &😀.txt".into(),
        b"original\0binary\xff".to_vec(),
        1,
        1,
    );
    let accepted = c.upload_file(SELECTED, column, item, &upload).unwrap();
    assert_eq!(accepted.name, "a+b &😀.txt");
    assert!(accepted.can_remove);
    assert_eq!(
        c.upload_file(SELECTED, column, item, &upload).unwrap(),
        accepted
    );
    assert_eq!(
        c.read_file(SELECTED, column, item, accepted.id).unwrap(),
        upload.content
    );
    let page = c.read_files(SELECTED, column, item, 0).unwrap();
    assert_eq!((page.item_revision, page.total_count), (2, 1));
    assert_eq!(
        c.read_file(SIBLING, sibling_column, item, accepted.id),
        Err(EditError::Missing)
    );
    assert_eq!(
        c.read_files(HIDDEN, column, item, 0),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        EditClient::new(s.host.port).read_file(SELECTED, column, item, accepted.id),
        Err(EditError::SessionRejected)
    );
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 2,
                value: CellValue::Files(0)
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.remove_file(
            SELECTED,
            column,
            item,
            accepted.id,
            &RemoveColumnFile::new(1, 1)
        ),
        Err(EditError::Conflict)
    );
    // A role change applies to content, count projection and every write immediately.
    let actor: Uuid = db
        .query_one(
            "SELECT owner_id FROM column_files WHERE id=$1",
            &[&accepted.id],
        )
        .unwrap()
        .get(0);
    db.execute("UPDATE accounts SET role='viewer' WHERE id=$1", &[&actor])
        .unwrap();
    let read = c.read_files(SELECTED, column, item, 0).unwrap();
    assert!(!read.files[0].can_remove);
    assert_eq!(
        c.read_file(SELECTED, column, item, accepted.id).unwrap(),
        upload.content
    );
    assert_eq!(
        c.remove_file(
            SELECTED,
            column,
            item,
            accepted.id,
            &RemoveColumnFile::new(2, 1)
        ),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        c.upload_file(SELECTED, column, item, &upload),
        Err(EditError::PermissionDenied)
    );
    db.execute("UPDATE accounts SET role='member' WHERE id=$1", &[&actor])
        .unwrap();
    let other = Uuid::from_u128(9499);
    db.execute(
        "UPDATE column_files SET owner_id=$2 WHERE id=$1",
        &[&accepted.id, &other],
    )
    .unwrap();
    assert!(!c.read_files(SELECTED, column, item, 0).unwrap().files[0].can_remove);
    assert_eq!(
        c.remove_file(
            SELECTED,
            column,
            item,
            accepted.id,
            &RemoveColumnFile::new(2, 1)
        ),
        Err(EditError::PermissionDenied)
    );
    db.execute("UPDATE accounts SET role='owner' WHERE id=$1", &[&actor])
        .unwrap();
    assert!(c.read_files(SELECTED, column, item, 0).unwrap().files[0].can_remove);
    // Forced commit failure rolls back bytes and revision together.
    db.batch_execute("CREATE FUNCTION reject_file_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'reject'; END $$;
        CREATE CONSTRAINT TRIGGER file_commit AFTER INSERT ON column_files DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION reject_file_commit()").unwrap();
    let failed = UploadColumnFile::new(Uuid::from_u128(9404), "rollback".into(), vec![1], 2, 1);
    assert_eq!(
        c.upload_file(SELECTED, column, item, &failed),
        Err(EditError::AccessUnavailable)
    );
    assert_eq!(
        c.read_files(SELECTED, column, item, 0)
            .unwrap()
            .item_revision,
        2
    );
    db.batch_execute("DROP TRIGGER file_commit ON column_files")
        .unwrap();
    // Browser login is separate from the native bearer; cookie and binding are required.
    let password = Uuid::new_v4().to_string();
    let browser_actor = f.seed_account("file-browser", &password, boardcraft_account::Role::Member);
    db.execute("INSERT INTO workspace_members SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1",&[&SELECTED,&browser_actor]).unwrap();
    db.execute(
        "INSERT INTO board_subscribers VALUES($1,$2)",
        &[&SELECTED, &browser_actor],
    )
    .unwrap();
    let web = boardcraft_server::Host::start_web_api(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let login = browser_transport::send(
        web.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &serde_json::json!({"identifier":"file-browser","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!("/web/api/navigation/files/{SELECTED}/{column}/{item}?offset=0");
    for half in [&pair[..1], &pair[1..]] {
        assert!(matches!(
            browser_transport::send(web.port, "GET", &path, &authority, half, "").status,
            401 | 403
        ));
    }
    let reply = browser_transport::send(web.port, "GET", &path, &authority, &pair, "");
    assert_eq!(reply.status, 200);
    let browser_page: FilePage = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(browser_page.total_count, 1);
    assert!(!browser_page.files[0].can_remove);
    // Unknown URL query keys are not expressible through the typed GraphQL
    // arguments; the file page is addressed by board/column/item/offset only.
    // Raw binary HTTP verifies byte preservation and same-origin mutation policy.
    let binary = |method: &str, path: &str, fields: &[(&str, &str)], body: &[u8]| {
        use std::io::{Read, Write};
        let mut stream =
            std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, web.port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(6)))
            .unwrap();
        write!(stream,"{method} {path} HTTP/1.0\r\nHost: {authority}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n",body.len()).unwrap();
        for (key, value) in fields {
            write!(stream, "{key}: {value}\r\n").unwrap();
        }
        stream.write_all(b"\r\n").unwrap();
        stream.write_all(body).unwrap();
        let mut response = Vec::new();
        stream.take(32768).read_to_end(&mut response).unwrap();
        let split = response
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap();
        let head = std::str::from_utf8(&response[..split]).unwrap();
        let status = head
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let content_type = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("Content-Type"))
            .map(|(_, value)| value.trim().to_owned());
        (status, content_type, response[split + 4..].to_vec())
    };
    let download = format!(
        "/web/api/navigation/files/{SELECTED}/{column}/{item}/{}",
        accepted.id
    );
    let (status, kind, bytes) = binary("GET", &download, &pair, &[]);
    assert_eq!(status, 200);
    assert_eq!(kind.as_deref(), Some("application/octet-stream"));
    assert_eq!(bytes, upload.content);
    let browser_upload = UploadColumnFile::new(
        Uuid::from_u128(9405),
        "web.bin".into(),
        vec![0, 255, 1],
        2,
        1,
    );
    let upload_path = format!("/web/api{}", browser_upload.path(SELECTED, column, item));
    assert_eq!(
        binary("POST", &upload_path, &pair, &browser_upload.content).0,
        403
    );
    assert_eq!(
        binary(
            "POST",
            &upload_path,
            &[pair[0], pair[1], ("Origin", "http://untrusted.invalid")],
            &browser_upload.content
        )
        .0,
        403
    );
    assert_eq!(
        binary(
            "POST",
            &upload_path,
            &[pair[0], pair[1], ("Origin", &origin)],
            &browser_upload.content
        )
        .0,
        200
    );
    c.remove_file(
        SELECTED,
        column,
        item,
        accepted.id,
        &RemoveColumnFile::new(3, 1),
    )
    .unwrap();
    c.remove_file(
        SELECTED,
        column,
        item,
        accepted.id,
        &RemoveColumnFile::new(3, 1),
    )
    .unwrap();
    assert_eq!(
        c.read_file(SELECTED, column, item, accepted.id),
        Err(EditError::Missing)
    );
    assert_eq!(
        c.read_files(SELECTED, column, item, 0).unwrap().total_count,
        1
    );
}

#[test]
fn tags_edits_and_suggestions_respect_board_workspace_lifecycle_and_exact_query() {
    use boardcraft_client::{
        CellEdit, CellValue, EditClient, EditError, SaveAutomationRule, TagsValue,
    };
    use selection::{HIDDEN, SELECTED, SIBLING, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let tags = Uuid::from_u128(8201);
    let sibling_tags = Uuid::from_u128(8202);
    let hidden_tags = Uuid::from_u128(8203);
    let item = Uuid::from_u128(61);
    let hidden_item = Uuid::from_u128(8204);
    let mut db = f.connect();
    for (board, column) in [
        (SELECTED, tags),
        (SIBLING, sibling_tags),
        (HIDDEN, hidden_tags),
    ] {
        db.execute("INSERT INTO board_columns(id,board_id,title,kind,position,width) VALUES($1,$2,'Tags','tags',1,160)", &[&column, &board]).unwrap();
    }
    db.execute(
        "INSERT INTO board_items(id,board_id,title,position) VALUES($1,$2,'Hidden',0)",
        &[&hidden_item, &HIDDEN],
    )
    .unwrap();
    for (board, column, item, values) in [
        (
            SIBLING,
            sibling_tags,
            Uuid::from_u128(62),
            vec!["alpha", "Beta"],
        ),
        (HIDDEN, hidden_tags, hidden_item, vec!["Secret"]),
    ] {
        db.execute("INSERT INTO item_cells(board_id,column_id,item_id,kind,label_ids,revision) VALUES($1,$2,$3,'tags',$4,1)", &[&board, &column, &item, &values]).unwrap();
    }
    let save = |value: Option<Vec<String>>| {
        c.save_cell(
            SELECTED,
            tags,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Tags(value.map(TagsValue::new)),
            },
        )
    };
    let saved = save(Some(vec!["Alpha".into(), "needle & +/😀".into()])).unwrap();
    assert_eq!(saved.revision, 2);
    assert_eq!(
        save(Some(vec!["Alpha".into(), "needle & +/😀".into()])).unwrap(),
        saved
    );
    assert_eq!(
        c.list_tags(SELECTED, "").unwrap(),
        ["Alpha", "needle & +/😀"]
    );
    assert_eq!(c.list_tags(SELECTED, " & +/😀").unwrap(), ["needle & +/😀"]);
    assert_eq!(c.list_tags(SELECTED, "NEEDLE").unwrap(), ["needle & +/😀"]);
    assert_eq!(
        c.list_tags(SELECTED, &"😀".repeat(51)),
        Err(EditError::TagsFormat)
    );
    assert_eq!(c.list_tags(HIDDEN, ""), Err(EditError::PermissionDenied));
    let before = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(
        save(Some(vec!["bad".into(), "BAD".into()])),
        Err(EditError::TagsFormat)
    );
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), before);
    db.execute(
        "UPDATE board_policies SET kind='main' WHERE board_id IN ($1,$2)",
        &[&SELECTED, &SIBLING],
    )
    .unwrap();
    let minimum: String = db
        .query_one(
            "SELECT min(tag) FROM unnest(ARRAY['Alpha','alpha']) tag",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        c.list_tags(SELECTED, "").unwrap(),
        [minimum, "Beta".into(), "needle & +/😀".into()]
    );
    db.execute(
        "UPDATE board_columns SET state=1 WHERE id=$1",
        &[&sibling_tags],
    )
    .unwrap();
    assert_eq!(c.list_tags(SELECTED, "beta").unwrap(), Vec::<String>::new());
    db.execute(
        "UPDATE board_columns SET state=0 WHERE id=$1",
        &[&sibling_tags],
    )
    .unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE id=$1",
        &[&Uuid::from_u128(62)],
    )
    .unwrap();
    assert!(c.list_tags(SELECTED, "beta").unwrap().is_empty());
    db.execute(
        "UPDATE board_items SET state=0 WHERE id=$1",
        &[&Uuid::from_u128(62)],
    )
    .unwrap();
    db.execute(
        "UPDATE board_groups SET active=false WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    assert!(c.list_tags(SELECTED, "beta").unwrap().is_empty());
    db.execute(
        "UPDATE board_groups SET active=true WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    db.execute(
        "UPDATE board_policies SET active=false WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    assert!(c.list_tags(SELECTED, "beta").unwrap().is_empty());
    db.execute(
        "UPDATE board_policies SET active=true WHERE board_id=$1",
        &[&SIBLING],
    )
    .unwrap();
    let closed_workspace = Uuid::from_u128(8205);
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) SELECT $1,creator_id,'Closed',1,true,false FROM board_policies WHERE board_id=$2", &[&closed_workspace, &HIDDEN]).unwrap();
    db.execute(
        "UPDATE board_policies SET workspace_id=$1,kind='main' WHERE board_id=$2",
        &[&closed_workspace, &HIDDEN],
    )
    .unwrap();
    assert!(c.list_tags(SELECTED, "secret").unwrap().is_empty());
    db.execute(
        "UPDATE workspaces SET is_open=true,active=false WHERE id=$1",
        &[&closed_workspace],
    )
    .unwrap();
    assert!(c.list_tags(SELECTED, "secret").unwrap().is_empty());
    db.execute(
        "UPDATE workspaces SET active=true WHERE id=$1",
        &[&closed_workspace],
    )
    .unwrap();
    assert_eq!(c.list_tags(SELECTED, "secret").unwrap(), ["Secret"]);
    db.execute(
        "UPDATE workspaces SET is_open=false WHERE id=$1",
        &[&closed_workspace],
    )
    .unwrap();
    let bounded: Vec<String> = (0..60).map(|index| format!("tag {index:02}")).collect();
    db.execute(
        "UPDATE item_cells SET label_ids=$1 WHERE column_id=$2",
        &[&bounded, &sibling_tags],
    )
    .unwrap();
    assert_eq!(c.list_tags(SELECTED, "tag ").unwrap(), bounded[..50]);
    // Fill the earlier navigation page without tags. The later sibling board
    // must remain a suggestion source even beyond the catalog's 2,000-row cap.
    db.execute("WITH inserted AS (INSERT INTO boards(id) SELECT gen_random_uuid() FROM generate_series(1,2001) RETURNING id)
        INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
        SELECT i.id,b.workspace_id,'Earlier',-1,'main',b.creator_id,true
        FROM inserted i CROSS JOIN board_policies b WHERE b.board_id=$1", &[&SELECTED]).unwrap();
    assert_eq!(c.list_tags(SELECTED, "tag ").unwrap(), bounded[..50]);
    db.execute(
        "UPDATE item_cells SET label_ids=ARRAY['alpha','Beta'] WHERE column_id=$1",
        &[&sibling_tags],
    )
    .unwrap();
    let password = Uuid::new_v4().to_string();
    let browser_actor = f.seed_account("tag-browser", &password, boardcraft_account::Role::Member);
    db.execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$1 FROM board_policies WHERE board_id=$2", &[&browser_actor, &SELECTED]).unwrap();
    let web = boardcraft_server::Host::start_web_api(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let authority = format!("127.0.0.1:{}", web.port);
    let origin = format!("http://{authority}");
    let login = browser_transport::send(
        web.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &serde_json::json!({"identifier":"tag-browser","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!(
        "/web/api/navigation/tags/{SELECTED}?q={}",
        boardcraft_client::encode_query(" & +/😀")
    );
    assert_eq!(
        browser_transport::send(web.port, "GET", &path, &authority, &[], "").status,
        401
    );
    let suggested = browser_transport::send(web.port, "GET", &path, &authority, &pair, "");
    assert_eq!(suggested.status, 200);
    assert_eq!(
        serde_json::from_str::<Vec<String>>(&suggested.body).unwrap(),
        ["needle & +/😀"]
    );
    let too_long = format!("/web/api/navigation/tags/{SELECTED}?q={}", "x".repeat(101));
    let rejected = browser_transport::send(web.port, "GET", &too_long, &authority, &pair, "");
    assert_eq!(rejected.status, 422);
    assert_eq!(
        EditError::from_validation_body(&rejected.body),
        EditError::TagsFormat
    );
    db.execute(
        "DELETE FROM workspace_members WHERE account_id=$1",
        &[&browser_actor],
    )
    .unwrap();
    assert_eq!(
        browser_transport::send(web.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    db.execute(
        "UPDATE accounts SET role='owner' WHERE username='reader'",
        &[],
    )
    .unwrap();
    let status = c.read_status(SELECTED).unwrap().column_id;
    let recipe = SaveAutomationRule { id:format!("custom-{}",Uuid::new_v4().simple()),expected_revision:0,name:"Tags changed".into(),enabled:true,
        definition:serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":tags},"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let changed = save(Some(vec!["Gamma".into()])).unwrap();
    assert_eq!(changed.revision, 3);
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.item_id == item && cell.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs
        .runs
        .iter()
        .find(|run| run.rule_id == recipe.id)
        .unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(
        snapshot["trigger"]["before"],
        serde_json::json!(["Alpha", "needle & +/😀"])
    );
    assert_eq!(snapshot["trigger"]["after"], serde_json::json!(["Gamma"]));
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    db.batch_execute("ALTER TABLE item_activity ADD CHECK(after_value <> '[\"rollback\"]')")
        .unwrap();
    assert!(save(Some(vec!["rollback".into()])).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let cleared = save(None).unwrap();
    assert_eq!(cleared.value, CellValue::Tags(None));
    assert_eq!(save(Some(vec![])).unwrap(), cleared);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.list_tags(SELECTED, "").unwrap(), ["alpha", "Beta"]);
    db.execute(
        "UPDATE accounts SET role='member' WHERE username='reader'",
        &[],
    )
    .unwrap();
    s.membership(&f, false);
    assert_eq!(
        fresh.list_tags(SELECTED, ""),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn tags_conditions_load_exact_accepted_arrays_when_another_column_triggers() {
    use boardcraft_client::{
        AutomationOutcome, CellEdit, CellValue, EditClient, SaveAutomationRule, TagsValue,
    };
    use selection::{SELECTED, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let tags = Uuid::from_u128(8301);
    let text = Uuid::from_u128(8302);
    let item = Uuid::from_u128(61);
    let mut db = f.connect();
    db.execute("INSERT INTO board_columns(id,board_id,title,kind,position,width) VALUES($1,$3,'Tags','tags',1,160),($2,$3,'Notes','text',2,160)", &[&tags, &text, &SELECTED]).unwrap();
    let exact = vec!["First".to_owned(), "Exact, second &😀".to_owned()];
    let accepted = c
        .save_cell(
            SELECTED,
            tags,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Tags(Some(TagsValue::new(exact.clone()))),
            },
        )
        .unwrap();
    assert_eq!(
        accepted.value,
        CellValue::Tags(Some(TagsValue::new(exact.clone())))
    );
    db.execute(
        "UPDATE accounts SET role='owner' WHERE username='reader'",
        &[],
    )
    .unwrap();
    let status = c.read_status(SELECTED).unwrap().column_id;
    let recipe = SaveAutomationRule { id:format!("custom-{}",Uuid::new_v4().simple()), expected_revision:0, name:"Accepted Tags condition".into(), enabled:true,
        definition:serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":text},"conditions":[{"column_id":tags,"operator":"is_not_empty"}],"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let write_text = |value: &str| {
        c.save_cell(
            SELECTED,
            text,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some(value.into())),
            },
        )
        .unwrap()
    };
    let status_value = || {
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .into_iter()
            .find(|cell| cell.item_id == item)
            .unwrap()
            .value
    };
    write_text("populated");
    assert_eq!(status_value().as_deref(), Some("done"));
    c.set_status(SELECTED, status, item, 1, None).unwrap();
    // Seed the persisted predicate independently of the generic editor's value
    // catalogue, which currently admits only empty/nonempty Tags conditions.
    // Membership of the second exact tag rejects both first-tag and joined-string projections.
    let conditions = serde_json::json!([
        {"column_id":tags,"operator":"is","value":exact[1]},
        {"column_id":tags,"operator":"is_not","value":exact.join(",")}
    ])
    .to_string();
    db.execute("UPDATE automations SET definition=jsonb_set(definition,'{conditions}',$3::text::jsonb) WHERE board_id=$1 AND name=$2", &[&SELECTED, &recipe.name, &conditions]).unwrap();
    write_text("exact second member");
    assert_eq!(status_value().as_deref(), Some("done"));
    c.set_status(SELECTED, status, item, 1, None).unwrap();
    let cleared = c
        .save_cell(
            SELECTED,
            tags,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Tags(None),
            },
        )
        .unwrap();
    assert_eq!(cleared.value, CellValue::Tags(None));
    write_text("cleared");
    assert_eq!(status_value(), None);
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run_for = |after: &str| {
        runs.runs
            .iter()
            .find(|run| {
                let snapshot: serde_json::Value =
                    serde_json::from_str(&run.trigger_snapshot).unwrap();
                run.rule_id == recipe.id
                    && snapshot["trigger"]["after"] == serde_json::json!([after])
            })
            .unwrap()
    };
    assert_eq!(run_for("populated").outcome, AutomationOutcome::Succeeded);
    assert_eq!(
        run_for("exact second member").outcome,
        AutomationOutcome::Succeeded
    );
    assert_eq!(
        run_for("cleared").outcome,
        AutomationOutcome::ConditionNotMet
    );
    let empty = serde_json::json!([{"column_id":tags,"operator":"is_empty"}]).to_string();
    db.execute("UPDATE automations SET definition=jsonb_set(definition,'{conditions}',$3::text::jsonb) WHERE board_id=$1 AND name=$2", &[&SELECTED, &recipe.name, &empty]).unwrap();
    write_text("empty matches");
    assert_eq!(status_value().as_deref(), Some("done"));
}

#[test]
fn item_activity_only_commits_one_update_on_retry_and_hydrates_the_card() {
    use boardcraft_client::{BoardLogQuery, EditClient, SavePost};
    use selection::{SELECTED, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let item = uuid::Uuid::from_u128(61);
    let input = SavePost {
        id: uuid::Uuid::new_v4(),
        parent_id: None,
        item_revision: 1,
        body: "Check reply history".into(),
        body_format: "markdown".into(),
        attachments: vec![],
    };
    let accepted = c.save_post(SELECTED, item, &input).unwrap();
    c.save_post(SELECTED, item, &input).unwrap();
    let log = c.board_log(SELECTED, &Default::default()).unwrap();
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].description, "Created post");
    assert!(log.entries[0].after.is_empty());
    let page = c
        .board_log(
            SELECTED,
            &BoardLogQuery {
                tab: "updates".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].post.as_ref(), Some(&accepted.posts[0]));
    assert_eq!(page.entries[0].revision, accepted.item_revision);
    let query = r#"query Activity($boardId:UUID!, $itemId:UUID!, $since:DateTime, $offset:Int=0, $aiOnly:Boolean!=false) {
        boardActivity(boardId:$boardId,offset:$offset,chatId:null,turnId:null,actorId:null,
            search:"post",since:$since,columnName:null,groupId:null,aiOnly:$aiOnly) {
            entries {id boardId boardName itemId postId itemName actorId actorName actorAvatarDataUrl occurredAt
                description columnName previousValue previousColor currentColor currentValue
                fields {field label before after truncated} undoChatId undoChangeId canUndo undoStatus undoReason}
            hasMore
        }
        boardLastViewed(boardId:$boardId,offset:$offset){entries{personId name avatarDataUrl viewedAt} hasMore}
        boardActivityUpdates(boardId:$boardId,offset:$offset){
            entries{postId itemId itemName groupName post{id authorId createdAt html mentionHtml sourceId
                sourceLikeCount replyCount postReactions{reactionType personId}} files{id name size contentType}} hasMore
        }
        exportBoardActivity(boardId:$boardId,since:$since,aiOnly:$aiOnly){fileName contentType contentBase64 rows}
        itemActivity(boardId:$boardId,itemId:$itemId,offset:$offset,search:null){
            entries{id sourceId occurredAt actorName event description columnName previousValue currentValue}
            hasMore totalCount capturedAt notice
        }
    }"#;
    let read = || {
        browser_transport::send(s.host.port,"POST","/graphql",&format!("127.0.0.1:{}",s.host.port),
        &[("Authorization",&format!("Bearer {}",s.token.encoded()))],
        &serde_json::json!({"query":query,"variables":{"boardId":SELECTED,"itemId":item,"since":"2020-01-01T00:00:00Z"}}).to_string())
    };
    let r = read();
    assert_eq!(r.status, 200, "{}", r.body);
    let result: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert!(result.get("errors").is_none(), "{result}");
    let data = &result["data"];
    assert_eq!(data["boardActivity"]["entries"][0]["actorName"], "reader");
    assert_eq!(
        data["boardActivity"]["entries"][0]["postId"],
        input.id.to_string()
    );
    assert_eq!(
        data["boardActivityUpdates"]["entries"][0]["post"]["html"],
        accepted.posts[0]
            .html
            .as_deref()
            .unwrap_or("Check reply history")
    );
    assert_eq!(data["itemActivity"]["totalCount"], 1);
    assert_eq!(data["exportBoardActivity"]["rows"], 1);
    assert!(
        data["exportBoardActivity"]["contentBase64"]
            .as_str()
            .unwrap()
            .starts_with("UEs")
    );
    s.membership(&f, false);
    let denied = read();
    assert!(!denied.body.contains("Check reply history") && !denied.body.contains("UEsDB"));
}

#[test]
fn item_activity_only_undoes_owned_unmodified_pal_receipts() {
    use boardcraft_board::{BoardId, ItemId, history};
    use boardcraft_client::{BoardLogQuery, EditClient, EditError, NameEdit};
    use selection::{SELECTED, Selection};
    use uuid::Uuid;
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let board = BoardId::new(SELECTED).unwrap();
    let item = ItemId::new(Uuid::from_u128(61)).unwrap();
    let mut db = f.connect();
    let owner: Uuid = db
        .query_one("SELECT id FROM accounts WHERE username='reader'", &[])
        .unwrap()
        .get(0);
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    db.execute(
        "INSERT INTO pal_chats(id,owner_id) VALUES($1,$2)",
        &[&chat, &owner],
    )
    .unwrap();
    db.execute("INSERT INTO pal_turns(id,chat_id,owner_id,prompt,state) VALUES($1,$2,$3,'Rename Ink','running')",&[&turn,&chat,&owner]).unwrap();
    let pal_edit = |db: &mut postgres::Client, revision| {
        let mut tx = db.transaction().unwrap();
        let tool = Uuid::new_v4();
        tx.execute("UPDATE pal_turns SET state='running' WHERE id=$1", &[&turn])
            .unwrap();
        tx.execute("INSERT INTO pal_messages(id,chat_id,turn_id,role,body) VALUES ($1,$2,$3,'tool','Rename')",&[&tool,&chat,&turn]).unwrap();
        let outcome = history::rename_item(
            &mut tx,
            board,
            item,
            revision,
            "From Pal",
            owner,
            "reader",
            history::RenameAutomation::Apply,
        )
        .unwrap();
        assert!(
            history::record_pal_change(
                &mut tx,
                tool,
                owner,
                board,
                item,
                outcome.revision,
                "name",
            )
                .unwrap()
        );
        tx.commit().unwrap();
    };
    pal_edit(&mut db, 1);
    let filters = BoardLogQuery {
        ai_only: true,
        ..Default::default()
    };
    let page = c.board_log(SELECTED, &filters).unwrap();
    let id = page.entries[0].undo_id.unwrap();
    assert_eq!(c.undo_board_log(SELECTED, id), Err(EditError::Conflict));
    db.execute(
        "UPDATE pal_turns SET state='completed' WHERE id=$1",
        &[&turn],
    )
    .unwrap();
    assert_eq!(
        c.board_log(SELECTED, &filters).unwrap().entries[0].undo_status,
        "ready"
    );
    let reply=browser_transport::send(s.host.port,"POST","/graphql",&format!("127.0.0.1:{}",s.host.port),
        &[("Authorization",&format!("Bearer {}",s.token.encoded()))],
        &serde_json::json!({
            "query":"query Receipt($chatId:UUID,$turnId:UUID){boardActivity(chatId:$chatId,turnId:$turnId,aiOnly:true){entries{undoChatId undoChangeId canUndo fields{before after}}}}",
            "variables":{"chatId":chat,"turnId":turn}
        }).to_string());
    assert_eq!(reply.status, 200, "{}", reply.body);
    let result: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
    let receipt = &result["data"]["boardActivity"]["entries"][0];
    assert_eq!(receipt["undoChatId"], chat.to_string(), "{result}");
    assert_eq!(receipt["undoChangeId"], id.to_string());
    assert_eq!(receipt["canUndo"], true);
    assert_eq!(receipt["fields"][0]["before"], "Ink");
    assert_eq!(receipt["fields"][0]["after"], "From Pal");
    c.undo_board_log(SELECTED, id).unwrap();
    c.undo_board_log(SELECTED, id).unwrap();
    assert_eq!(
        c.read_main_table_item(SELECTED, item.as_uuid())
            .unwrap()
            .title,
        "Ink"
    );
    assert_eq!(
        c.board_log(SELECTED, &filters).unwrap().entries[0].undo_status,
        "undone"
    );
    assert_eq!(c.item_activity(SELECTED, item.as_uuid()).unwrap().len(), 2);
    pal_edit(&mut db, 3);
    db.execute(
        "UPDATE pal_turns SET state='completed' WHERE id=$1",
        &[&turn],
    )
    .unwrap();
    c.rename_main_table_item(
        SELECTED,
        item.as_uuid(),
        &NameEdit {
            revision: 4,
            title: "Keep mine".into(),
        },
    )
    .unwrap();
    let page = c.board_log(SELECTED, &filters).unwrap();
    assert_eq!(page.entries[0].undo_status, "conflict");
    assert_eq!(
        c.undo_board_log(SELECTED, page.entries[0].undo_id.unwrap()),
        Err(EditError::Conflict)
    );
    assert_eq!(
        c.read_main_table_item(SELECTED, item.as_uuid())
            .unwrap()
            .title,
        "Keep mine"
    );
}

#[test]
fn item_activity_only_commits_with_a_changed_rename() {
    use boardcraft_client::{EditClient, EditError, NameEdit};
    use selection::{SELECTED, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let item = uuid::Uuid::from_u128(61);
    let rename = |title: &str, revision| {
        c.rename_main_table_item(
            SELECTED,
            item,
            &NameEdit {
                title: title.into(),
                revision,
            },
        )
    };
    assert!(c.item_activity(SELECTED, item).unwrap().is_empty());
    assert_eq!(rename(" Ink ", 1).unwrap().revision, 1);
    assert_eq!(rename("", 1), Err(EditError::InvalidDraft));
    assert_eq!(rename("Ink with wash", 1).unwrap().revision, 2);
    assert_eq!(rename("Ink with wash", 2).unwrap().revision, 2);
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 1);
    let row = &entries[0];
    assert_eq!(
        (
            &*row.before,
            &*row.after,
            &*row.actor_name,
            &*row.field,
            row.revision
        ),
        ("Ink", "Ink with wash", "reader", "name", 2)
    );
    assert!(row.occurred_at.ends_with('Z'));
    assert!(
        c.item_activity(SELECTED, uuid::Uuid::from_u128(73))
            .unwrap()
            .is_empty()
    );
    let mut filters = boardcraft_client::BoardLogQuery::default();
    let page = c.board_log(SELECTED, &filters).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].item_name, "Ink with wash");
    assert_eq!(page.entries[0].before, "Ink");
    assert_eq!(page.entries[0].undo_id, None);
    assert_eq!(
        c.captured_item_activity(SELECTED, item, 0, "wash")
            .unwrap()
            .total_count,
        1
    );
    filters.search = "WASH".into();
    assert_eq!(c.board_log(SELECTED, &filters).unwrap().entries.len(), 1);
    assert!(
        c.export_board_log(SELECTED, &filters)
            .unwrap()
            .starts_with(b"PK")
    );
    filters.actor = "someone else".into();
    assert!(c.board_log(SELECTED, &filters).unwrap().entries.is_empty());
    for tab in ["updates", "viewers"] {
        c.board_log(
            SELECTED,
            &boardcraft_client::BoardLogQuery {
                tab: tab.into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    // Force a failure at the history insert after the title update has run.
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'rollback')")
        .unwrap();
    assert!(rename("rollback", 2).is_err());
    assert_eq!(
        c.read_main_table_item(SELECTED, item).unwrap().title,
        "Ink with wash"
    );
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), entries);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), entries);
    let mut reopened = fresh.board_log(SELECTED, &Default::default()).unwrap();
    assert!(reopened.server_time_ms.unwrap() >= page.server_time_ms.unwrap());
    reopened.server_time_ms = page.server_time_ms;
    assert_eq!(reopened, page);
    s.membership(&f, false);
    assert_eq!(
        fresh.board_log(SELECTED, &Default::default()),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        fresh.export_board_log(SELECTED, &Default::default()),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        fresh.item_activity(SELECTED, item),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn status_cell_known_revision_clear_history_and_recovery() {
    use boardcraft_client::{EditClient, EditError, NameEdit};
    use selection::{SELECTED, SIBLING, Selection};

    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let client = || EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let c = client();
    let t = c.read_status(SELECTED).unwrap();
    let col = t.column_id;
    let ink = uuid::Uuid::from_u128(61);
    let set =
        |rev, key: Option<&str>| c.set_status(SELECTED, col, ink, rev, key.map(str::to_owned));
    assert!(
        t.cells
            .iter()
            .all(|cell| cell.value.is_none() && cell.revision == 1)
    );
    assert_eq!(set(1, None).unwrap().revision, 1);
    assert_eq!(set(0, None), Err(EditError::Conflict));
    assert_eq!(set(-1, Some("working")), Err(EditError::Conflict));
    assert_eq!(set(2, Some("working")), Err(EditError::Conflict));
    assert_eq!(set(1, Some("working")).unwrap().revision, 2);
    assert_eq!(set(1, Some("working")).unwrap().revision, 2);
    assert_eq!(set(1, Some("unknown")), Err(EditError::InvalidDraft));
    assert_eq!(
        c.set_status(SIBLING, col, ink, 1, None),
        Err(EditError::Missing)
    );
    s.membership(&f, false);
    assert_eq!(set(1, None), Err(EditError::PermissionDenied));
    assert_eq!(c.read_status(SELECTED), Err(EditError::PermissionDenied));
    s.membership(&f, true);
    let recovered = client().read_status(SELECTED).unwrap();
    assert_eq!(col, recovered.column_id);
    let current = recovered
        .cells
        .iter()
        .find(|cell| cell.item_id == ink)
        .unwrap();
    assert_eq!(current.value.as_deref(), Some("working"));
    let renamed = c
        .rename_main_table_item(
            SELECTED,
            ink,
            &NameEdit {
                title: "Ink with wash".into(),
                revision: 1,
            },
        )
        .unwrap();
    assert_eq!(renamed.revision, 3);
    assert_eq!(
        client()
            .read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .find(|cell| cell.item_id == ink)
            .unwrap()
            .revision,
        3
    );
    // Scalar values use any observed positive item baseline, including one
    // captured before a name or another Status edit.
    assert_eq!(set(1, Some("done")).unwrap().revision, 4);
    assert_eq!(set(1, None).unwrap().revision, 5);
    assert_eq!(set(0, Some("stuck")), Err(EditError::Conflict));
    let rows = client().read_status(SELECTED).unwrap().cells;
    assert!(rows.iter().all(|r| r.value.is_none()));
    assert_eq!(rows.iter().find(|r| r.item_id == ink).unwrap().revision, 5);
    let entries = c.item_activity(SELECTED, ink).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|e| (&*e.field, &*e.before, &*e.after, e.revision))
            .collect::<Vec<_>>(),
        [
            ("Status", "Done", "", 5),
            ("Status", "Working on it", "Done", 4),
            ("name", "Ink", "Ink with wash", 3),
            ("Status", "", "Working on it", 2),
        ]
    );
    assert!(entries.iter().all(|e| e.actor_name == "reader"));
    // A failed history insert rolls back the value and the shared revision.
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'Stuck')")
        .unwrap();
    assert!(set(5, Some("stuck")).is_err());
    assert_eq!(client().read_status(SELECTED).unwrap().cells, rows);
    assert_eq!(c.item_activity(SELECTED, ink).unwrap(), entries);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_status(SELECTED).unwrap().cells, rows);
    assert_eq!(fresh.item_activity(SELECTED, ink).unwrap(), entries);
}

#[test]
fn native_and_browser_status_save_reads_the_changed_cell_on_a_large_board() {
    use boardcraft_client::{
        AutomationOutcome, CellEdit, CellValue, ColumnKind, GroupSelection, NameEdit,
        SavedStatusLabel, StatusCell, StatusChoice, StatusEdit, StatusLabelEdit,
        StatusLabelRevisions, StatusLabels, TableWindow, TypedCell, ViewFilters, gql,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;

    let case = create::Case::new();
    let token =
        boardcraft_account::sign_in(&case.f.schema.config, "reader", &case.password).unwrap();
    let native = EditClient::with_bearer(case.host.port, token.encoded()).unwrap();
    let primary = native
        .read_column_structure(SELECTED)
        .unwrap()
        .columns
        .into_iter()
        .find(|column| column.kind == ColumnKind::Status)
        .unwrap()
        .id;
    let secondary = Uuid::new_v4();
    let progress = Uuid::new_v4();
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    let mut db = case.f.connect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-90','Review item',10+n FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &filler],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position)
         VALUES($1,$2,'Review status','status',1)",
        &[&secondary, &SELECTED],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position,progress_sources,progress_weights)
         VALUES($1,$2,'Progress','progress_tracking',2,ARRAY[$3::uuid],ARRAY[10000]::smallint[])",
        &[&progress, &SELECTED, &primary],
    )
    .unwrap();
    for (column, final_value, group) in [(primary, "done", "g-20"), (secondary, "stuck", "g-90")] {
        let definition = json!({
            "trigger":{"kind":"column_changed","column_id":column,"value":"working"},
            "conditions":[],
            "actions":[
                {"kind":"change_status","column_id":column,"value":final_value},
                {"kind":"move_to_group","value":group},
            ],
        })
        .to_string();
        db.execute(
            "INSERT INTO automations(id,board_id,name,trigger,action,enabled,created_by,definition)
             VALUES($1,$2,$3,'When Status changes','Change Status',true,$4,$5::text::jsonb)",
            &[
                &Uuid::new_v4(),
                &SELECTED,
                &final_value,
                &case.member,
                &definition,
            ],
        )
        .unwrap();
    }

    let structure = native.read_main_table_structure(SELECTED).unwrap();
    let count = structure.groups()[0].item_count();
    assert!(count > 500);
    let offset = count - 2;
    let item = filler[500];
    let initial = native.read_main_table_window(SELECTED, offset, 2).unwrap();
    let filters = ViewFilters {
        group_ids: vec!["g-90".into(), "g-20".into()],
        ..ViewFilters::default()
    };
    let query = filters.main_table_query("");
    let browser = |method, path: &str, body: &serde_json::Value| {
        case.request(Some(&case.pair), method, path, body)
    };
    let projected_before = native
        .read_projected_table_item(SELECTED, item, "", &filters)
        .unwrap();
    assert_eq!(projected_before.offset, offset + 1);
    let review = |rank, revision, group, counts, column, value: &str| {
        let history = native.item_activity(SELECTED, item).unwrap();
        let runs = native.automation_history(SELECTED, None, 0).unwrap();
        let layout = native
            .read_main_table_structure_with_filters(SELECTED, "", &filters)
            .unwrap();
        assert_eq!(
            layout
                .groups()
                .iter()
                .map(|group| (group.id(), group.item_count()))
                .collect::<Vec<_>>(),
            counts
        );
        let placement = case
            .f
            .connect()
            .query_one(
                "SELECT group_id,group_revision FROM board_items WHERE board_id=$1 AND id=$2",
                &[&SELECTED, &item],
            )
            .unwrap();
        assert_eq!(
            (placement.get::<_, &str>(0), placement.get::<_, i64>(1)),
            (group, revision)
        );
        let request = gql::translate(
            "GET",
            &format!("/navigation/boards/{SELECTED}/main-table/window/0/1?{query}&item={item}"),
            None,
        )
        .unwrap();
        let reply = browser(
            "POST",
            "/web/api/graphql",
            &json!({"query":request.document,"variables":request.variables}),
        );
        assert_eq!(reply.status, 200);
        let browser_row =
            gql::decode::<TableWindow>(&request, &serde_json::from_str(&reply.body).unwrap())
                .unwrap()
                .0
                .checked_projected_item(item)
                .unwrap();
        let native_row = native
            .read_projected_table_item(SELECTED, item, "", &filters)
            .unwrap();
        for exact in [native_row, browser_row] {
            assert_eq!(exact.offset, rank);
            assert_eq!(exact.items.len(), 1);
            assert_eq!(
                (exact.items[0].id, exact.items[0].revision),
                (item, revision)
            );
            assert_eq!(exact.board_revision, initial.board_revision);
            assert_eq!(exact.view_revision, initial.view_revision);
            assert_eq!(exact.search_revision, layout.search_revision());
            assert_ne!(exact.search_revision, projected_before.search_revision);
            assert!(exact.columns.cells.iter().any(|cell| cell.item_id == item
                && cell.column_id == column
                && cell.revision == revision
                && cell.value == CellValue::Status(Some(value.into()))));
        }
        assert_eq!(
            native
                .read_main_table_window(SELECTED, offset, 1)
                .unwrap()
                .items,
            [initial.items[0].clone()]
        );
        assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
        assert_eq!(native.automation_history(SELECTED, None, 0).unwrap(), runs);
    };
    let saved = native
        .set_status(SELECTED, primary, item, 1, Some("working".into()))
        .unwrap();
    assert_eq!(
        (saved.item_id, saved.revision, saved.value.as_deref()),
        (item, 2, Some("done"))
    );
    review(
        count,
        2,
        "g-20",
        [("g-90", count - 1), ("g-10", 0), ("g-20", 2)],
        primary,
        "done",
    );

    let secondary_path = format!("/web/api/navigation/status/{SELECTED}/{secondary}/{item}");
    let draft = serde_json::to_value(CellEdit {
        revision: 2,
        value: CellValue::Status(Some("working".into())),
    })
    .unwrap();
    let write = gql::translate(
        "PUT",
        &format!("/navigation/columns/{SELECTED}/{secondary}/{item}"),
        Some(&draft),
    )
    .unwrap();
    let reply = browser(
        "POST",
        "/web/api/graphql",
        &json!({"query":write.document,"variables":write.variables}),
    );
    assert_eq!(reply.status, 200);
    let saved = gql::decode::<TypedCell>(&write, &serde_json::from_str(&reply.body).unwrap())
        .unwrap()
        .0;
    assert_eq!(
        (saved.item_id, saved.revision, saved.value),
        (item, 3, CellValue::Status(Some("stuck".into())))
    );
    review(
        offset + 1,
        3,
        "g-90",
        [("g-90", count), ("g-10", 0), ("g-20", 1)],
        secondary,
        "stuck",
    );

    let window = native.read_main_table_window(SELECTED, offset, 2).unwrap();
    let read = gql::translate(
        "GET",
        &format!("/navigation/boards/{SELECTED}/main-table/window/{offset}/2"),
        None,
    )
    .unwrap();
    let reply = browser(
        "POST",
        "/web/api/graphql",
        &json!({"query":read.document,"variables":read.variables}),
    );
    assert_eq!(reply.status, 200);
    let (browser_window, _): (TableWindow, _) =
        gql::decode(&read, &serde_json::from_str(&reply.body).unwrap()).unwrap();
    let browser_window = browser_window.checked(offset, 2).unwrap();
    for updated in [&window, &browser_window] {
        assert_eq!(updated.board_revision, initial.board_revision);
        assert_eq!(updated.view_revision, initial.view_revision);
        assert_eq!(updated.items[0], initial.items[0]);
        assert_eq!((updated.items[1].id, updated.items[1].revision), (item, 3));
        for (column, value) in [
            (primary, CellValue::Status(Some("done".into()))),
            (secondary, CellValue::Status(Some("stuck".into()))),
            (progress, CellValue::ProgressTracking(10_000)),
        ] {
            assert!(updated.columns.cells.iter().any(|cell| cell.item_id == item
                && cell.column_id == column
                && cell.revision == 3
                && cell.value == value));
        }
    }

    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(
        history
            .iter()
            .map(|entry| (
                &*entry.field,
                &*entry.before,
                &*entry.after,
                entry.revision,
                &*entry.actor_name
            ))
            .collect::<Vec<_>>(),
        [
            ("Review status", "", "Stuck", 3, "reader"),
            ("Status", "", "Done", 2, "reader")
        ]
    );
    db.batch_execute(
        "ALTER TABLE item_activity ADD CONSTRAINT reject_review_status_activity
         CHECK (field <> 'Review status' OR after_value <> 'Done')",
    )
    .unwrap();
    assert_eq!(
        browser(
            "PUT",
            &secondary_path,
            &json!({"revision":3,"value":"done"})
        )
        .status,
        503
    );
    let after_failure = native.read_main_table_window(SELECTED, offset, 2).unwrap();
    assert_eq!(after_failure.items, window.items);
    assert_eq!(after_failure.columns.cells, window.columns.cells);
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT reject_review_status_activity")
        .unwrap();

    let [first, rejected, last] = [filler[497], filler[498], filler[499]];
    let renamed = native
        .rename_main_table_item(
            SELECTED,
            rejected,
            &NameEdit {
                title: "Review item renamed separately".into(),
                revision: 1,
            },
        )
        .unwrap();
    assert_eq!(renamed.revision, 2);
    db.batch_execute("ALTER TABLE item_activity ADD CHECK (field <> 'Status' OR revision <> 3)")
        .unwrap();
    let blank = ViewFilters {
        include_empty_status: true,
        ..filters.clone()
    };
    let blank_query = blank.main_table_query("");
    let groups = |filters| {
        let table = native
            .read_main_table_structure_with_filters(SELECTED, "", filters)
            .unwrap();
        assert_eq!(table.revision(), initial.board_revision);
        assert_eq!(table.view_revision(), initial.view_revision);
        table
    };
    let count = |layout: &boardcraft_client::MainTableRead| layout.groups()[0].item_count();
    let original_count = count(&groups(&filters));
    let blank_count = count(&groups(&blank));
    let rejected_before = native
        .read_projected_table_item(SELECTED, rejected, "", &blank)
        .unwrap();
    assert_eq!(rejected_before.items, [renamed]);
    let rejected_history = native.item_activity(SELECTED, rejected).unwrap();
    let browser_graphql = |method, path: &str, input: Option<&serde_json::Value>| {
        let request = gql::translate(method, path, input).unwrap();
        let reply = browser(
            "POST",
            "/web/api/graphql",
            &json!({"query":request.document,"variables":request.variables}),
        );
        assert_eq!(reply.status, 200);
        let body: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
        (request, body)
    };
    let browser_status = |column, target, edit: &StatusEdit| {
        let (request, body) = browser_graphql(
            "PUT",
            &format!("/navigation/status/{SELECTED}/{column}/{target}"),
            Some(&json!(edit)),
        );
        gql::decode::<StatusCell>(&request, &body).map(|(cell, _)| cell)
    };
    let browser_save = |target, revision, value: &str| {
        browser_status(
            primary,
            target,
            &StatusEdit {
                revision,
                value: Some(value.into()),
                operation_id: None,
            },
        )
    };
    let browser_row = |target, query: &str| {
        let path =
            format!("/navigation/boards/{SELECTED}/main-table/window/0/1?{query}&item={target}");
        let (request, body) = browser_graphql("GET", &path, None);
        gql::decode::<TableWindow>(&request, &body)
            .unwrap()
            .0
            .checked_projected_item(target)
            .unwrap()
    };
    let mut removed = 0;
    for (target, rank) in [(first, offset - 2), (rejected, offset - 1), (last, offset)] {
        let result = if target == first {
            native.set_status(SELECTED, primary, target, 1, Some("stuck".into()))
        } else {
            browser_save(target, 1, "stuck")
        };
        let (revision, value) = if target == rejected {
            assert_eq!(result, Err(EditError::AccessUnavailable));
            (2, None)
        } else {
            let saved = result.unwrap();
            assert_eq!((saved.item_id, saved.revision), (target, 2));
            assert_eq!(saved.value.as_deref(), Some("stuck"));
            removed += 1;
            (2, Some("stuck"))
        };
        let layout = groups(&filters);
        assert_eq!(count(&layout), original_count);
        let exact = native
            .read_projected_table_item(SELECTED, target, "", &filters)
            .unwrap();
        for row in [exact, browser_row(target, &query)] {
            assert_eq!(row.offset, rank);
            assert_eq!((row.items[0].id, row.items[0].revision), (target, revision));
            assert_eq!(row.search_revision, layout.search_revision());
            let cell = row.status.unwrap().cells.remove(0);
            assert_eq!(
                (cell.item_id, cell.revision, cell.value.as_deref()),
                (target, revision, value)
            );
            if let Some(value) = value {
                assert!(row.columns.cells.iter().any(|cell| {
                    cell.item_id == target
                        && cell.column_id == primary
                        && cell.revision == revision
                        && cell.value == CellValue::Status(Some(value.into()))
                }));
            }
        }
        let blank_layout = groups(&blank);
        assert_eq!(count(&blank_layout), blank_count - removed);
        let filtered = native
            .read_projected_table_item(SELECTED, target, "", &blank)
            .unwrap();
        for row in [filtered, browser_row(target, &blank_query)] {
            assert_eq!(row.search_revision, blank_layout.search_revision());
            assert_eq!(row.items.is_empty(), target != rejected);
        }
        let rejected_row = native
            .read_projected_table_item(SELECTED, rejected, "", &blank)
            .unwrap();
        assert_eq!(rejected_row.offset, rejected_before.offset - 1);
        assert_eq!(rejected_row.items, rejected_before.items);
        assert_eq!(rejected_row.search_revision, blank_layout.search_revision());
    }
    for target in [first, last] {
        let activity = native.item_activity(SELECTED, target).unwrap();
        assert_eq!(activity.len(), 1);
        let saved = &activity[0];
        assert_eq!(
            (saved.field.as_str(), saved.after.as_str(), saved.revision),
            ("Status", "Stuck", 2)
        );
    }
    assert_eq!(
        native.item_activity(SELECTED, rejected).unwrap(),
        rejected_history
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(
        native
            .read_main_table_window(SELECTED, offset + 1, 1)
            .unwrap()
            .items,
        [window.items[1].clone()]
    );

    let search = "Review item";
    let search_query = ViewFilters::default().main_table_query(search);
    let read_group = |group, board_revision| {
        let native_group = native
            .read_group_selection(SELECTED, group, search)
            .unwrap();
        let path = format!(
            "/navigation/boards/{SELECTED}/main-table/group-selection?group={group}&{search_query}"
        );
        let (request, body) = browser_graphql("GET", &path, None);
        let browser_group = gql::decode::<GroupSelection>(&request, &body)
            .unwrap()
            .0
            .checked(group, search)
            .unwrap();
        for read in [&native_group, &browser_group] {
            assert_eq!(read.board_revision, board_revision);
            assert_eq!(read.view_revision, initial.view_revision);
            assert_eq!(read.search_revision, native_group.search_revision);
            assert_eq!(read.items, native_group.items);
        }
        native_group
    };
    let read_page = |start, len, board_revision| {
        let native_page = native
            .read_main_table_window_with_search(SELECTED, start, len, search)
            .unwrap();
        let path =
            format!("/navigation/boards/{SELECTED}/main-table/window/{start}/{len}?{search_query}");
        let (request, body) = browser_graphql("GET", &path, None);
        let browser_page = gql::decode::<TableWindow>(&request, &body)
            .unwrap()
            .0
            .checked(start, len)
            .unwrap();
        for read in [&native_page, &browser_page] {
            assert_eq!(read.board_revision, board_revision);
            assert_eq!(read.view_revision, initial.view_revision);
            assert_eq!(read.search_revision, native_page.search_revision);
            assert_eq!(read.items, native_page.items);
            assert_eq!(read.status, native_page.status);
            assert_eq!(read.columns.columns, native_page.columns.columns);
            assert_eq!(read.columns.cells, native_page.columns.cells);
        }
        native_page
    };
    let mut board_revision = initial.board_revision;
    let selected = read_group("g-90", board_revision);
    let cached = read_page(0, 48, board_revision);
    let adjacent = read_page(48, 48, board_revision);
    let cached_target = &selected.items[0];
    let unloaded_target = &selected.items[496];
    assert_eq!(cached.items, selected.items[..48]);
    assert_eq!(adjacent.items, selected.items[48..96]);
    assert_eq!(
        [cached_target.id, unloaded_target.id],
        [filler[0], filler[496]]
    );
    assert_eq!([cached_target.revision, unloaded_target.revision], [1, 1]);
    let saved_cached = native
        .set_status(
            SELECTED,
            primary,
            cached_target.id,
            cached_target.revision,
            Some("stuck".into()),
        )
        .unwrap();
    let saved_unloaded =
        browser_save(unloaded_target.id, unloaded_target.revision, "stuck").unwrap();

    let updated = read_group("g-90", board_revision);
    let layout = native
        .read_main_table_structure_with_search(SELECTED, search)
        .unwrap();
    assert_eq!(layout.revision(), initial.board_revision);
    assert_eq!(layout.view_revision(), initial.view_revision);
    assert_eq!(updated.search_revision, layout.search_revision());
    assert_ne!(updated.search_revision, selected.search_revision);
    assert_eq!(layout.groups()[0].item_count(), selected.items.len());
    let mut expected = selected.items;
    expected[0].revision = 2;
    expected[496].revision = 2;
    assert_eq!(updated.items, expected);

    let refreshed = read_page(0, 48, board_revision);
    let adjacent_after = read_page(48, 48, board_revision);
    assert_eq!(adjacent_after.items, adjacent.items);
    assert_eq!(adjacent_after.status, adjacent.status);
    assert_eq!(refreshed.items[1..], cached.items[1..]);
    let later_page = read_page(480, 48, board_revision);
    for (page, start, saved) in [
        (refreshed, 0, saved_cached),
        (later_page, 480, saved_unloaded),
    ] {
        assert_eq!(page.search_revision, layout.search_revision());
        assert_eq!(page.items, updated.items[start..start + page.items.len()]);
        assert_eq!((saved.revision, saved.value.as_deref()), (2, Some("stuck")));
        assert!(page.status.unwrap().cells.contains(&saved));
    }

    let review_key = "source-0".to_owned();
    db.execute(
        "UPDATE status_labels SET position=$2 WHERE column_id=$1 AND key='empty'",
        &[&secondary, &i16::MAX],
    )
    .unwrap();
    db.execute(
        "INSERT INTO status_labels(column_id,key,label,color,position)
         VALUES ($1,$2,'Requires approval','#123456',4)",
        &[&secondary, &review_key],
    )
    .unwrap();
    let read_positions = || {
        case.f
            .connect()
            .query(
                "SELECT key,position FROM status_labels WHERE column_id=$1 ORDER BY position",
                &[&secondary],
            )
            .unwrap()
            .into_iter()
            .map(|row| (row.get::<_, String>(0), row.get::<_, i16>(1)))
            .collect::<Vec<_>>()
    };
    let positions = read_positions();
    assert_eq!(positions.last(), Some(&("empty".into(), i16::MAX)));
    let browser_palette = |column| {
        let path = format!("/navigation/status/{SELECTED}/{column}/labels");
        let (request, body) = browser_graphql("GET", &path, None);
        gql::decode::<StatusLabels>(&request, &body).map(|(labels, _)| labels)
    };
    let read_palette = |column| {
        let labels = native.read_status_labels(SELECTED, column).unwrap();
        assert_eq!(browser_palette(column).unwrap(), labels);
        labels
    };
    let palette = read_palette(secondary);
    assert!(!palette.can_edit);
    assert_eq!(
        palette
            .choices
            .iter()
            .map(|choice| choice.key.as_str())
            .collect::<Vec<_>>(),
        ["working", "done", "stuck", review_key.as_str(), "empty"]
    );
    let review_index = palette
        .choices
        .iter()
        .position(|choice| choice.key == review_key)
        .unwrap();
    let original_choice = &palette.choices[review_index];
    assert_eq!(original_choice.label, "Requires approval");
    let primary_palette = read_palette(primary);
    assert!(
        primary_palette
            .choices
            .iter()
            .all(|choice| choice.key != review_key)
    );
    let browser_label = |edit: &StatusLabelEdit| {
        let (request, body) = browser_graphql(
            "PUT",
            &format!("/navigation/status/{SELECTED}/{secondary}/labels/{review_key}"),
            Some(&serde_json::to_value(edit).unwrap()),
        );
        gql::decode_status_label_save(&request, &body).map(|(label, _)| label)
    };

    let browser_secondary = |target, edit: &CellEdit| {
        let (request, body) = browser_graphql(
            "PUT",
            &format!("/navigation/columns/{SELECTED}/{secondary}/{target}"),
            Some(&serde_json::to_value(edit).unwrap()),
        );
        gql::decode::<TypedCell>(&request, &body).map(|(cell, _)| cell)
    };
    let mut expected = updated.items;
    let mut search_revision = updated.search_revision;
    for (revision, value) in [(3, Some(review_key.clone())), (4, None)] {
        let edit = CellEdit {
            revision: revision - 1,
            value: CellValue::Status(value),
        };
        let written = [
            native
                .save_cell(SELECTED, secondary, filler[0], &edit)
                .unwrap(),
            browser_secondary(filler[496], &edit).unwrap(),
        ];
        let selected_after = read_group("g-90", board_revision);
        assert_ne!(selected_after.search_revision, search_revision);
        search_revision = selected_after.search_revision;
        for (saved, rank) in written.iter().zip([0, 496]) {
            expected[rank].revision = revision;
            let item = &expected[rank];
            assert_eq!(saved.item_id, item.id);
            assert_eq!(saved.column_id, secondary);
            assert_eq!(saved.revision, revision);
            assert_eq!(saved.value, edit.value);
            for row in [
                native
                    .read_projected_table_item(SELECTED, item.id, search, &ViewFilters::default())
                    .unwrap(),
                browser_row(item.id, &search_query),
            ] {
                assert_eq!(row.offset, rank);
                assert_eq!(row.items.as_slice(), std::slice::from_ref(item));
                assert_eq!(row.search_revision, search_revision);
                assert!(row.columns.cells.contains(saved));
                let status = row.status.unwrap();
                assert_eq!(status.column_id, primary);
                assert_eq!(status.cells[0].value.as_deref(), Some("stuck"));
            }
            let start = rank / 48 * 48;
            let page = read_page(start, 48, board_revision);
            assert_eq!(
                page.items,
                selected_after.items[start..start + page.items.len()]
            );
            assert!(page.columns.cells.contains(saved));
        }
        assert_eq!(selected_after.items, expected);
        assert_eq!(
            read_page(48, 48, board_revision).columns.cells,
            adjacent.columns.cells
        );

        if revision == 3 {
            let updated_choice = StatusChoice {
                key: review_key.clone(),
                label: "Approved for review".into(),
                color: "#2468AC".into(),
                state: 0,
            };
            let patch = |choice: &StatusChoice| StatusLabelEdit {
                label: Some(choice.label.clone()),
                color: Some(choice.color.clone()),
            };
            let rename = patch(&updated_choice);
            assert_eq!(
                native.save_status_label(SELECTED, secondary, &review_key, &rename),
                Err(EditError::PermissionDenied)
            );
            assert_eq!(browser_label(&rename), Err(EditError::PermissionDenied));
            assert_eq!(read_palette(secondary), palette);

            let mut set_role = |role: &str| {
                db.execute(
                    "UPDATE accounts SET role=$1 WHERE id=$2",
                    &[&role, &case.member],
                )
                .unwrap();
            };
            set_role("owner");
            assert_eq!(
                native.save_status_label(SELECTED, secondary, "source-1", &rename),
                Err(EditError::InvalidDraft)
            );
            let mut expected_palette = palette.clone();
            expected_palette.can_edit = true;
            let column_revision = |page: &TableWindow| {
                page.columns
                    .columns
                    .iter()
                    .find(|column| column.id == secondary)
                    .unwrap()
                    .revision
            };
            let mut expected_column_revision = column_revision(&cached);
            let mut check_label = |saved: SavedStatusLabel, choice: &StatusChoice, delta| {
                assert_eq!(&saved.choice, choice);
                assert_eq!(
                    saved.revisions,
                    Some(StatusLabelRevisions {
                        previous_board_revision: board_revision,
                        board_revision: board_revision + delta,
                        previous_column_revision: expected_column_revision,
                        column_revision: expected_column_revision + delta,
                    })
                );
                expected_palette.choices[review_index] = choice.clone();
                assert_eq!(read_palette(secondary), expected_palette);
                assert_eq!(read_palette(primary).choices, primary_palette.choices);
                assert_eq!(read_positions(), positions);
                board_revision += delta;
                expected_column_revision += delta;
                let group = read_group("g-90", board_revision);
                assert_eq!(group.items, expected);
                assert_eq!(group.search_revision, search_revision);
                for (start, saved_cell) in [0, 480].into_iter().zip(&written) {
                    let page = read_page(start, 48, board_revision);
                    assert_eq!(page.items, expected[start..start + page.items.len()]);
                    assert_eq!(page.search_revision, search_revision);
                    assert_eq!(column_revision(&page), expected_column_revision);
                    assert!(page.columns.cells.contains(saved_cell));
                }
                let page = read_page(48, 48, board_revision);
                assert_eq!(page.items, adjacent.items);
                assert_eq!(page.columns.cells, adjacent.columns.cells);
            };
            check_label(
                native
                    .save_status_label(SELECTED, secondary, &review_key, &rename)
                    .unwrap(),
                &updated_choice,
                1,
            );
            check_label(browser_label(&rename).unwrap(), &updated_choice, 0);
            check_label(
                browser_label(&patch(original_choice)).unwrap(),
                original_choice,
                1,
            );
            let new_choice = StatusChoice {
                key: format!("l-{}", Uuid::new_v4()),
                label: "Pending confirmation".into(),
                color: "#112233".into(),
                state: 0,
            };
            let added = native
                .save_status_label(SELECTED, secondary, &new_choice.key, &patch(&new_choice))
                .unwrap();
            assert_eq!(added.choice, new_choice);
            assert_eq!(
                added.revisions,
                Some(StatusLabelRevisions {
                    previous_board_revision: board_revision,
                    board_revision: board_revision + 1,
                    previous_column_revision: expected_column_revision,
                    column_revision: expected_column_revision + 1,
                })
            );
            board_revision += 1;
            let mut expected_positions = positions.clone();
            expected_positions.insert(review_index + 1, (new_choice.key.clone(), 5));
            assert_eq!(read_positions(), expected_positions);
            expected_palette
                .choices
                .insert(review_index + 1, new_choice);
            assert_eq!(read_palette(secondary), expected_palette);
            set_role("member");
        }
    }
    for target in [filler[0], filler[496]] {
        assert_eq!(
            native
                .item_activity(SELECTED, target)
                .unwrap()
                .iter()
                .map(|entry| (
                    entry.field.as_str(),
                    entry.before.as_str(),
                    entry.after.as_str(),
                    entry.revision
                ))
                .collect::<Vec<_>>(),
            [
                ("Review status", "Requires approval", "", 4),
                ("Review status", "", "Requires approval", 3),
                ("Status", "", "Stuck", 2),
            ]
        );
    }

    let source_before = read_group("g-90", board_revision);
    let destination_before = read_group("g-20", board_revision);
    let first_page = read_page(0, 48, board_revision);
    let [cached, unloaded, distant] = [46, 97, 301].map(|rank| &source_before.items[rank]);
    assert_eq!(
        [cached.id, unloaded.id, distant.id],
        [filler[46], filler[97], filler[301]]
    );
    assert_eq!(&first_page.items[46], cached);
    assert!(destination_before.items.is_empty());
    let targets = [cached.id, unloaded.id, distant.id];
    // Arrival order must not determine where automatically moved rows land.
    let saved_distant = browser_save(distant.id, distant.revision, "working").unwrap();
    // Review a committed save without its reply and a save that rolled back.
    let cached_edit = StatusEdit {
        revision: cached.revision,
        value: Some("working".into()),
        operation_id: Some(Uuid::new_v4()),
    };
    let unloaded_edit = StatusEdit {
        revision: unloaded.revision,
        value: Some("working".into()),
        operation_id: Some(Uuid::new_v4()),
    };
    drop(
        native
            .set_status_edit(SELECTED, primary, cached.id, &cached_edit)
            .unwrap(),
    );
    db.batch_execute(&format!(
        "ALTER TABLE item_activity ADD CONSTRAINT bulk_status_interrupted
         CHECK (item_id <> '{}'::uuid OR field <> 'Status')",
        unloaded.id
    ))
    .unwrap();
    assert_eq!(
        browser_status(primary, unloaded.id, &unloaded_edit),
        Err(EditError::AccessUnavailable)
    );
    let reviewed_source = read_group("g-90", board_revision);
    let reviewed_destination = read_group("g-20", board_revision);
    let accepted = &reviewed_destination.items[0];
    assert_eq!((accepted.id, accepted.revision), (cached.id, 2));
    assert_eq!(reviewed_destination.items.len(), 2);
    assert_eq!(reviewed_destination.items[1].id, distant.id);
    assert_eq!(reviewed_source.items.len(), source_before.items.len() - 2);
    assert_eq!(&reviewed_source.items[96], unloaded);
    assert_eq!(
        reviewed_source.search_revision,
        reviewed_destination.search_revision
    );
    assert_ne!(
        reviewed_source.search_revision,
        source_before.search_revision
    );

    let runs_before_review = native.automation_history(SELECTED, None, 0).unwrap();
    let accepted_activity = native.item_activity(SELECTED, cached.id).unwrap();
    let review_status = |expected: &boardcraft_client::SavedItem, rank| {
        let row = native
            .read_projected_table_item(SELECTED, expected.id, search, &ViewFilters::default())
            .unwrap();
        let browser = browser_row(expected.id, &search_query);
        for exact in [&row, &browser] {
            assert_eq!(exact.offset, rank);
            assert_eq!(exact.items.as_slice(), std::slice::from_ref(expected));
            assert_eq!(exact.board_revision, board_revision);
            assert_eq!(exact.view_revision, initial.view_revision);
            assert_eq!(exact.search_revision, reviewed_source.search_revision);
        }
        assert_eq!(row.columns.cells, browser.columns.cells);
        assert_eq!(row.status, browser.status);
        let mut status = row.status.unwrap();
        assert_eq!(status.column_id, primary);
        assert_eq!(status.cells.len(), 1);
        status.cells.remove(0)
    };
    let saved_cached = review_status(accepted, reviewed_source.items.len());
    let unsaved = review_status(unloaded, 96);
    assert_eq!(
        (saved_cached.revision, saved_cached.value.as_deref()),
        (2, Some("done"))
    );
    assert_eq!((unsaved.revision, unsaved.value), (unloaded.revision, None));
    let cached_retry = StatusEdit {
        revision: saved_cached.revision,
        ..cached_edit
    };
    assert_eq!(
        browser_status(primary, cached.id, &cached_retry),
        Ok(saved_cached.clone())
    );
    assert_eq!(
        native.set_status_edit(
            SELECTED,
            primary,
            cached.id,
            &StatusEdit {
                value: Some("stuck".into()),
                ..cached_retry.clone()
            },
        ),
        Err(EditError::Conflict)
    );
    assert_eq!(
        native.item_activity(SELECTED, cached.id).unwrap(),
        accepted_activity
    );
    assert!(
        native
            .item_activity(SELECTED, unloaded.id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        native.automation_history(SELECTED, None, 0).unwrap(),
        runs_before_review
    );

    db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT bulk_status_interrupted")
        .unwrap();
    let saved_unloaded = browser_status(
        primary,
        unloaded.id,
        &StatusEdit {
            revision: unsaved.revision,
            ..unloaded_edit
        },
    )
    .unwrap();

    let source = read_group("g-90", board_revision);
    let destination = read_group("g-20", board_revision);
    let layout = native
        .read_main_table_structure_with_search(SELECTED, search)
        .unwrap();
    assert_eq!(
        (layout.revision(), layout.view_revision()),
        (board_revision, initial.view_revision)
    );
    assert_eq!(source.search_revision, layout.search_revision());
    assert_eq!(destination.search_revision, layout.search_revision());
    assert_ne!(source_before.search_revision, layout.search_revision());
    assert_eq!(
        layout
            .groups()
            .iter()
            .map(|group| (group.id(), group.item_count()))
            .collect::<Vec<_>>(),
        [
            ("g-90", source_before.items.len() - 3),
            ("g-10", 0),
            ("g-20", 3)
        ]
    );
    assert_eq!(
        source.items.iter().collect::<Vec<_>>(),
        source_before
            .items
            .iter()
            .filter(|row| !targets.contains(&row.id))
            .collect::<Vec<_>>()
    );
    let later_page = read_page(480, 48, board_revision);
    assert_eq!(later_page.search_revision, layout.search_revision());
    assert!(later_page.items.ends_with(&destination.items));
    assert_eq!(
        later_page.items[..source.items.len() - 480],
        source.items[480..]
    );
    let saved = [saved_cached, saved_unloaded, saved_distant];
    let moves = db
        .query(
            "SELECT id,group_id,position,group_revision FROM board_items
         WHERE board_id=$1 AND id=ANY($2) ORDER BY position",
            &[&SELECTED, &&targets[..]],
        )
        .unwrap();
    let runs = native.automation_history(SELECTED, None, 0).unwrap();
    for (index, target) in targets.into_iter().enumerate() {
        let moved = &destination.items[index];
        let cell = &saved[index];
        assert_eq!((moved.id, moved.revision), (target, 2));
        assert_eq!(
            (cell.item_id, cell.revision, cell.value.as_deref()),
            (target, 2, Some("done"))
        );
        assert!(later_page.status.as_ref().unwrap().cells.contains(cell));
        let placement = &moves[index];
        assert_eq!(placement.get::<_, Uuid>(0), target);
        assert_eq!(placement.get::<_, &str>(1), "g-20");
        assert_eq!(placement.get::<_, i64>(2), [57, 108, 312][index]);
        assert_eq!(placement.get::<_, i64>(3), 2);
        let activity = native.item_activity(SELECTED, target).unwrap();
        assert_eq!(activity.len(), 1);
        let entry = &activity[0];
        assert_eq!(
            (
                entry.field.as_str(),
                entry.before.as_str(),
                entry.after.as_str(),
                entry.revision
            ),
            ("Status", "", "Done", 2)
        );
        let relevant_runs: Vec<_> = runs
            .runs
            .iter()
            .filter(|run| run.item_id == target.to_string())
            .collect();
        assert_eq!(relevant_runs.len(), 1);
        assert_eq!(
            (relevant_runs[0].item_revision, relevant_runs[0].outcome),
            (2, AutomationOutcome::Succeeded)
        );
    }
    let page = read_page(0, 48, board_revision);
    assert_eq!(page.items[..46], first_page.items[..46]);
    assert_eq!(page.items, source.items[..48]);
    let neighbor = first_page.items[45].id;
    let other_cells = |page: &TableWindow| {
        page.columns
            .cells
            .iter()
            .filter(|cell| cell.item_id == neighbor)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(other_cells(&page), other_cells(&first_page));

    let follow_on = json!({
        "trigger":{"kind":"column_changed","column_id":secondary,"value":"stuck"},
        "conditions":[],
        "actions":[{"kind":"change_status","column_id":secondary,"value":"done"}],
    })
    .to_string();
    db.execute(
        "INSERT INTO automations(id,board_id,name,trigger,action,enabled,created_by,definition)
         VALUES($1,$2,'Finish Review status','When Status changes','Change Status',true,$3,$4::text::jsonb)",
        &[&Uuid::new_v4(), &SELECTED, &case.member, &follow_on],
    )
    .unwrap();
    // The same token names a new operation in a different Status column. Its
    // first rule changes Working to Stuck and the following rule changes it to Done.
    drop(browser_status(secondary, cached.id, &cached_retry).unwrap());
    let history = native.item_activity(SELECTED, cached.id).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(
        (
            history[0].field.as_str(),
            history[0].after.as_str(),
            history[0].revision
        ),
        ("Review status", "Done", 3)
    );
    assert_eq!(&history[1..], &accepted_activity);
    let runs = native.automation_history(SELECTED, None, 0).unwrap();
    assert_eq!(
        runs.runs
            .iter()
            .filter(|run| run.item_id == cached.id.to_string())
            .count(),
        3
    );
    let secondary_retry = StatusEdit {
        revision: 3,
        ..cached_retry
    };
    assert_eq!(
        native.set_status_edit(SELECTED, secondary, cached.id, &secondary_retry),
        Ok(StatusCell {
            item_id: cached.id,
            revision: 3,
            value: Some("done".into()),
        })
    );
    let final_row = browser_row(cached.id, &search_query);
    assert_eq!(final_row.items[0].revision, 3);
    assert_eq!(
        final_row.status.unwrap().cells[0].value.as_deref(),
        Some("done")
    );
    assert_eq!(native.item_activity(SELECTED, cached.id).unwrap(), history);
    assert_eq!(native.automation_history(SELECTED, None, 0).unwrap(), runs);

    let deliberate_edit = StatusEdit {
        operation_id: Some(Uuid::new_v4()),
        ..secondary_retry.clone()
    };
    assert_eq!(
        browser_status(secondary, cached.id, &deliberate_edit),
        Ok(StatusCell {
            item_id: cached.id,
            revision: 4,
            value: Some("done".into()),
        })
    );
    let deliberate_runs = native.automation_history(SELECTED, None, 0).unwrap();
    let new_runs: Vec<_> = deliberate_runs
        .runs
        .iter()
        .filter(|run| run.item_revision == 4 && run.item_id == cached.id.to_string())
        .collect();
    assert_eq!(new_runs.len(), 2);
    assert_ne!(new_runs[0].rule_id, new_runs[1].rule_id);
    assert!(
        new_runs
            .iter()
            .all(|run| run.outcome == AutomationOutcome::Succeeded)
    );
    assert_eq!(native.item_activity(SELECTED, cached.id).unwrap(), history);

    case.catalog.membership(&case.f, false);
    assert_eq!(
        browser_status(secondary, cached.id, &secondary_retry),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        native
            .read_group_selection(SELECTED, "g-20", search)
            .unwrap_err(),
        EditError::PermissionDenied
    );
    assert_eq!(
        browser_save(distant.id, 2, "stuck"),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        native.read_status_labels(SELECTED, secondary),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(browser_palette(secondary), Err(EditError::PermissionDenied));
    assert_eq!(
        browser_secondary(
            filler[496],
            &CellEdit {
                revision: 4,
                value: CellValue::Status(Some("stuck".into())),
            }
        ),
        Err(EditError::PermissionDenied)
    );
}

#[path = "fixture/caller.rs"]
mod caller;

#[test]
fn typed_text_column_create_edit_clear_reopen_and_atomic_failures() {
    use boardcraft_client::{CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError};
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let client = || EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let c = client();
    let initial = c.read_columns(SELECTED).unwrap();
    assert!(!initial.can_manage);
    assert_eq!(initial.columns.len(), 1);
    assert_eq!(initial.columns[0].kind, ColumnKind::Status);
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "  Notes  ".into(),
        kind: ColumnKind::Text,
        position: 1,
        width: 180,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    assert!(created.can_manage);
    assert_eq!(created.actor_id, initial.actor_id);
    assert_eq!(created.board_revision, initial.board_revision + 1);
    let definition = created.columns.iter().find(|c| c.id == column).unwrap();
    assert_eq!(
        (
            &*definition.title,
            definition.position,
            definition.width,
            definition.revision
        ),
        ("Notes", 1, 180, 1)
    );
    assert_eq!(c.create_column(SELECTED, &input).unwrap(), created);
    assert!(
        created
            .cells
            .iter()
            .filter(|cell| cell.column_id == column)
            .all(|cell| cell.value == CellValue::Text(None) && cell.revision == 1)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, text: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Text(text.map(str::to_owned)),
            },
        )
    };
    assert_eq!(save(1, None).unwrap().revision, 2);
    assert_eq!(save(1, None).unwrap().revision, 2);
    let first_clear = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(first_clear.len(), 2);
    assert_ne!(first_clear[0].id, first_clear[1].id);
    assert!(first_clear.iter().all(|entry| entry.revision == 2
        && entry.field == "Notes"
        && entry.before.is_empty()
        && entry.after == "[]"));
    assert_eq!(save(0, Some("bad")), Err(EditError::Conflict));
    assert_eq!(save(3, Some("future")), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Status(Some("done".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(None)
            }
        ),
        Err(EditError::Missing)
    );
    let exact = "  Keep spaces\nðŸª´ notes  ";
    let saved = save(1, Some(exact)).unwrap();
    assert_eq!(
        (saved.revision, saved.value.clone()),
        (3, CellValue::Text(Some(exact.into())))
    );
    assert_eq!(save(1, Some(exact)).unwrap(), saved);
    assert_eq!(c.read_main_table_item(SELECTED, item).unwrap().revision, 3);
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 3);
    assert!(!entries[0].id.is_nil());
    assert_eq!(
        (&*entries[0].field, &*entries[0].before, &*entries[0].after),
        ("Notes", "", exact)
    );
    // A valid source-sized Text value exceeds the old request-body limit.
    let large = "x".repeat(100_000);
    assert_eq!(save(1, Some(&large)).unwrap().revision, 4);
    assert_eq!(
        save(4, Some(&format!("{large}x"))),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(save(1, None).unwrap().revision, 5);
    assert_eq!(save(1, Some("")).unwrap().revision, 5);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 5);
    // History and deferred COMMIT faults cannot leave a value or revision behind.
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'rollback')")
        .unwrap();
    assert!(save(5, Some("rollback")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    f.connect().batch_execute("ALTER TABLE item_cells ADD CONSTRAINT text_commit_failure UNIQUE(column_id,text_value) DEFERRABLE INITIALLY DEFERRED").unwrap();
    assert_eq!(save(5, Some("duplicate")).unwrap().revision, 6);
    let sibling_item = uuid::Uuid::from_u128(73);
    assert!(
        c.save_cell(
            SELECTED,
            column,
            sibling_item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("duplicate".into()))
            }
        )
        .is_err()
    );
    assert!(c.item_activity(SELECTED, sibling_item).unwrap().is_empty());
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(
        fresh.read_columns(SELECTED).unwrap(),
        c.read_columns(SELECTED).unwrap()
    );
    assert_eq!(
        fresh.item_activity(SELECTED, item).unwrap(),
        c.item_activity(SELECTED, item).unwrap()
    );
    let before_definition = fresh.read_columns(SELECTED).unwrap();
    let definition = before_definition
        .columns
        .iter()
        .find(|definition| definition.id == column)
        .unwrap();
    let update = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        board_revision: before_definition.board_revision,
        column_revision: definition.revision,
        title: "Updated Notes".into(),
        width: 220,
        ..input.clone()
    };
    let updated = fresh.create_column(SELECTED, &update).unwrap();
    assert_eq!(updated.board_revision, before_definition.board_revision + 1);
    let definition = updated
        .columns
        .iter()
        .find(|definition| definition.id == column)
        .unwrap();
    assert_eq!(
        (&*definition.title, definition.width, definition.revision),
        ("Updated Notes", 220, 2)
    );
    assert_eq!(updated.cells, before_definition.cells);
    assert_eq!(
        fresh.create_column(SELECTED, &update),
        Err(EditError::Conflict)
    );
    assert_eq!(fresh.create_column(SELECTED, &input).unwrap(), updated);
    f.connect()
        .execute(
            "UPDATE accounts SET role='viewer' WHERE username='reader'",
            &[],
        )
        .unwrap();
    assert!(fresh.read_columns(SELECTED).is_ok());
    assert_eq!(save(6, None), Err(EditError::PermissionDenied));
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
}
#[test]
fn typed_long_text_columns_preserve_raw_strings_limits_and_reopened_reads() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "  Long text  ".into(),
        kind: ColumnKind::LongText,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    let definition = created
        .columns
        .iter()
        .find(|value| value.id == column)
        .unwrap();
    assert_eq!(
        (definition.kind, definition.title.as_str(), definition.width),
        (ColumnKind::LongText, "Long text", 160)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, value: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::LongText(value.map(str::to_owned)),
            },
        )
    };
    let empty = save(1, Some("")).unwrap();
    assert_eq!(empty.value, CellValue::LongText(Some(String::new())));
    assert!(c.read_columns(SELECTED).unwrap().cells.contains(&empty));
    let raw = "  first\r\nsecond\n\n\tðŸ˜€ last  ";
    let saved = save(1, Some(raw)).unwrap();
    assert_eq!(saved.value, CellValue::LongText(Some(raw.into())));
    assert!(c.read_columns(SELECTED).unwrap().cells.contains(&saved));
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    let split_surrogate = format!("{}ðŸ˜€", "a".repeat(999));
    assert_eq!(save(1, Some(&split_surrogate)), Err(EditError::HostFault));
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(save(saved.revision + 1, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some(raw.into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::LongText(None)
            }
        ),
        Err(EditError::Missing)
    );
    let status = initial.columns[0].id;
    c.save_automation_rule(
        SELECTED,
        &SaveAutomationRule {
            id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
            expected_revision: 0,
            name: "Loaded long text condition".into(),
            enabled: true,
            definition: serde_json::from_value(serde_json::json!({
                "trigger":{"kind":"column_changed","column_id":status,"value":"done"},
                "conditions":[{"column_id":column,"operator":"is_not_empty"}],
                "actions":[{"kind":"change_status","column_id":status,"value":"working"}]
            }))
            .unwrap(),
        },
    )
    .unwrap();
    let automatic = c
        .set_status(SELECTED, status, item, 1, Some("done".into()))
        .unwrap();
    assert_eq!(automatic.value.as_deref(), Some("working"));
    // Exercise both the three-byte UTF-8 case and the larger JSON-escape case.
    let utf8_boundary = "\u{0800}".repeat(100_000);
    let utf8 = save(1, Some(&utf8_boundary)).unwrap();
    assert_eq!(utf8.value, CellValue::LongText(Some(utf8_boundary.clone())));
    assert_eq!(
        save(1, Some(&format!("{utf8_boundary}x"))),
        Err(EditError::InvalidDraft)
    );
    let escaped_boundary = "\u{0001}".repeat(100_000);
    let escaped = save(1, Some(&escaped_boundary)).unwrap();
    assert_eq!(escaped.value, CellValue::LongText(Some(escaped_boundary)));
    let cleared = save(1, None).unwrap();
    assert_eq!(cleared.value, CellValue::LongText(None));
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(
        fresh.read_columns(SELECTED).unwrap(),
        c.read_columns(SELECTED).unwrap()
    );
    assert!(
        fresh
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&cleared)
    );
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(save(1, Some(raw)), Err(EditError::PermissionDenied));
}

#[test]
fn typed_number_columns_keep_exact_values_history_effects_and_clear_after_reopen() {
    use boardcraft_client::{
        AutomationAction, AutomationActionKind, AutomationDefinition, AutomationTrigger,
        AutomationTriggerKind, CellEdit, CellValue, ColumnKind, CreateColumn, EditClient,
        EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let status = initial.columns[0].id;
    let column = uuid::Uuid::new_v4();
    let item = uuid::Uuid::from_u128(61);
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Budget".into(),
        kind: ColumnKind::Number,
        position: 2,
        width: 160,
        button: None,
        auto_number: None,
        progress_tracking: None,
        done_status_labels: None,
        formula: None,
        mirror: None,
        extraction: None,
        labels: None,
    };
    let created = c.create_column(SELECTED, &input).unwrap();
    assert_eq!(c.create_column(SELECTED, &input).unwrap(), created);
    assert!(
        created
            .columns
            .iter()
            .any(|definition| { definition.id == column && definition.kind == ColumnKind::Number })
    );
    assert!(
        created
            .cells
            .iter()
            .filter(|cell| cell.column_id == column)
            .all(|cell| cell.value == CellValue::Number(None) && cell.revision == 1)
    );
    let save = |revision, value: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Number(value.map(str::to_owned)),
            },
        )
    };
    assert_eq!(save(1, None).unwrap().revision, 2);
    assert_eq!(save(1, None).unwrap().revision, 2);
    let initialized = c.read_columns(SELECTED).unwrap();
    assert_eq!(save(0, Some("1")), Err(EditError::Conflict));
    assert_eq!(save(3, Some("1")), Err(EditError::Conflict));
    for (value, error) in [
        ("", EditError::NumberFormat),
        (" ", EditError::NumberFormat),
        ("1e3", EditError::NumberFormat),
        ("1,234", EditError::NumberFormat),
        ("NaN", EditError::NumberFormat),
        ("1.2.3", EditError::NumberFormat),
        ("79228162514264337593543950336", EditError::NumberFormat),
        ("0.00000000000000000000000000001", EditError::NumberInexact),
        ("79228162514264337593543950335.4", EditError::NumberInexact),
        ("79228162514264337593543950335.5", EditError::NumberFormat),
    ] {
        assert_eq!(save(1, Some(value)), Err(error), "{value}");
    }
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("1".into())),
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Number(None),
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), initialized);
    let first_clear = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(first_clear.len(), 2);
    assert!(first_clear.iter().all(|entry| entry.revision == 2
        && entry.field == "Budget"
        && entry.before.is_empty()
        && entry.after == "[]"));

    let exact = "9007199254740993";
    c.save_automation_rule(
        SELECTED,
        &SaveAutomationRule {
            id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
            expected_revision: 0,
            name: "Budget completes item".into(),
            enabled: true,
            definition: AutomationDefinition {
                trigger: AutomationTrigger {
                    kind: AutomationTriggerKind::ColumnChanged,
                    column_id: Some(column.to_string()),
                    value: Some(exact.into()),
                    previous_value: None,
                },
                conditions: Vec::new(),
                conditions_mode: Default::default(),
                action_groups: Vec::new(),
                actions: vec![AutomationAction {
                    kind: AutomationActionKind::ChangeStatus,
                    column_id: Some(status.to_string()),
                    value: Some("done".into()),
                    person_ids: Vec::new(),
                    days: 0,
                    recipient: None,
                    title: None,
                    message: None,
                    date_basis: None,
                }],
            },
        },
    )
    .unwrap();
    let saved = save(1, Some("+0009007199254740993")).unwrap();
    assert_eq!(
        (saved.revision, saved.value.clone()),
        (3, CellValue::Number(Some(exact.into())))
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.item_id == item
                && cell.revision == 3
                && cell.value.as_deref() == Some("done"))
    );
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries.iter().filter(|entry| entry.revision == 3).count(),
        2
    );
    assert!(entries.iter().all(|entry| !entry.id.is_nil()));
    assert!(
        entries.iter().any(|entry| entry.field == "Budget"
            && entry.before.is_empty()
            && entry.after == exact)
    );
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        1
    );
    assert_eq!(save(1, Some(exact)).unwrap(), saved);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), entries);
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        1
    );

    let fraction = "0.1234567890123456789012345678";
    let fractional = save(1, Some(fraction)).unwrap();
    assert_eq!(
        (fractional.revision, fractional.value),
        (4, CellValue::Number(Some(fraction.into())))
    );
    let stored: String = f
        .connect()
        .query_one(
            "SELECT number_value::text FROM item_cells WHERE column_id=$1 AND item_id=$2",
            &[&column, &item],
        )
        .unwrap()
        .get(0);
    assert_eq!(stored, fraction);
    let zero = save(1, Some("-0.00")).unwrap();
    assert_eq!(
        (zero.revision, zero.value),
        (5, CellValue::Number(Some("0.00".into())))
    );
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (6, CellValue::Number(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    let accepted = c.read_columns(SELECTED).unwrap();
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 7);
    assert!(
        entries.iter().any(|entry| entry.field == "Budget"
            && entry.before == fraction
            && entry.after == "0.00")
    );
    assert!(
        entries.iter().any(|entry| entry.field == "Budget"
            && entry.before == "0.00"
            && entry.after.is_empty())
    );
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> '42.50')")
        .unwrap();
    assert!(save(6, Some("42.50")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), entries);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), entries);
    s.membership(&f, false);
    assert_eq!(
        fresh.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 6,
                value: CellValue::Number(Some("2".into())),
            }
        ),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_number_scale_only_ack_differs_from_durable_read_and_drives_effects_once_per_revision() {
    use boardcraft_client::{
        AutomationAction, AutomationActionKind, AutomationCondition, AutomationConditionOperator,
        AutomationDefinition, AutomationTrigger, AutomationTriggerKind, CellEdit, CellValue,
        ColumnKind, CreateColumn, EditClient, EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let status = initial.columns[0].id;
    let column = uuid::Uuid::new_v4();
    let item = uuid::Uuid::from_u128(61);
    c.create_column(
        SELECTED,
        &CreateColumn {
            preserve_text_on_connect: false,
            connection_config: None,
            id: column,
            board_revision: initial.board_revision,
            column_revision: 0,
            title: "Budget".into(),
            kind: ColumnKind::Number,
            position: 1,
            width: 160,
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
    let save = |revision, value: &str| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Number(Some(value.into())),
            },
        )
    };
    let clocks =
        || {
            let row = f.connect().query_one(
            "SELECT i.revision,c.revision,f.revision,c.number_value::text FROM board_items i
             JOIN item_cells c ON c.item_id=i.id AND c.column_id=$2
             JOIN item_field_revisions f ON f.item_id=i.id AND f.field=$3
             WHERE i.board_id=$1 AND i.id=$4",
            &[&SELECTED, &column, &format!("cell:{column}"), &item],
        ).unwrap();
            (
                row.get::<_, i64>(0),
                row.get::<_, i64>(1),
                row.get::<_, i64>(2),
                row.get::<_, String>(3),
            )
        };
    let stored = save(1, "12.50").unwrap();
    assert_eq!(
        (stored.revision, stored.value),
        (2, CellValue::Number(Some("12.50".into())))
    );
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(clocks(), (2, 2, 2, "12.50".into()));
    let scaled = save(1, "12.500").unwrap();
    assert_eq!(
        (scaled.revision, scaled.value),
        (3, CellValue::Number(Some("12.500".into())))
    );
    assert_eq!(clocks(), (3, 2, 3, "12.50".into()));
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let durable = c.read_columns(SELECTED).unwrap();
    assert!(durable.cells.iter().any(|cell| cell.column_id == column
        && cell.item_id == item
        && cell.revision == 3
        && cell.value == CellValue::Number(Some("12.50".into()))));
    let repeated = save(1, "12.500").unwrap();
    assert_eq!(
        (repeated.revision, repeated.value),
        (4, CellValue::Number(Some("12.500".into())))
    );
    assert_eq!(clocks(), (4, 2, 4, "12.50".into()));
    let noop = save(1, "12.50").unwrap();
    assert_eq!(
        (noop.revision, noop.value),
        (4, CellValue::Number(Some("12.50".into())))
    );
    assert_eq!(clocks(), (4, 2, 4, "12.50".into()));
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(save(5, "12.500"), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("12.500".into())),
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Number(Some("12.500".into())),
            }
        ),
        Err(EditError::Missing)
    );

    let rule =
        |trigger_column: uuid::Uuid, trigger_value: &str, status_value: &str| SaveAutomationRule {
            id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
            expected_revision: 0,
            name: format!("Scale {status_value}"),
            enabled: true,
            definition: AutomationDefinition {
                trigger: AutomationTrigger {
                    kind: AutomationTriggerKind::ColumnChanged,
                    column_id: Some(trigger_column.to_string()),
                    value: Some(trigger_value.into()),
                    previous_value: None,
                },
                conditions: vec![AutomationCondition {
                    column_id: column.to_string(),
                    operator: AutomationConditionOperator::Is,
                    value: Some("12.5000".into()),
                }],
                conditions_mode: Default::default(),
                action_groups: Vec::new(),
                actions: vec![AutomationAction {
                    kind: AutomationActionKind::ChangeStatus,
                    column_id: Some(status.to_string()),
                    value: Some(status_value.into()),
                    person_ids: Vec::new(),
                    days: 0,
                    recipient: None,
                    title: None,
                    message: None,
                    date_basis: None,
                }],
            },
        };
    c.save_automation_rule(SELECTED, &rule(column, "12.5000", "done"))
        .unwrap();
    c.save_automation_rule(SELECTED, &rule(status, "done", "working"))
        .unwrap();
    let automatic = save(1, "12.5000").unwrap();
    assert_eq!(
        (automatic.revision, automatic.value),
        (5, CellValue::Number(Some("12.5000".into())))
    );
    assert_eq!(clocks(), (5, 2, 5, "12.50".into()));
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.item_id == item
                && cell.revision == 5
                && cell.value.as_deref() == Some("working"))
    );
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.field == "Budget")
            .count(),
        3
    );
    assert!(entries.iter().any(|entry| entry.field == "Status"
        && entry.revision == 5
        && entry.after == "Working on it"));
    let runs = c.automation_history(SELECTED, None, 0).unwrap().runs;
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|run| run.item_revision == 5
        && run.outcome == boardcraft_client::AutomationOutcome::Succeeded));
    assert_eq!(save(1, "12.50").unwrap().revision, 5);
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        2
    );
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert!(
        fresh
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.column_id == column
                && cell.item_id == item
                && cell.revision == 5
                && cell.value == CellValue::Number(Some("12.50".into())))
    );
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), entries);
    s.membership(&f, false);
    assert_eq!(
        fresh.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 5,
                value: CellValue::Number(Some("12.500".into())),
            }
        ),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(clocks(), (5, 2, 5, "12.50".into()));
}

#[test]
fn typed_rating_columns_keep_stars_scale_history_and_reopened_values() {
    use boardcraft_client::{
        AutomationConditionOperator, CellEdit, CellValue, ColumnKind, CreateColumn, EditClient,
        EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Rating".into(),
        kind: ColumnKind::Rating,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column
                && definition.kind == ColumnKind::Rating
                && definition.width == 160)
    );
    let item = uuid::Uuid::from_u128(61);
    assert!(created.cells.iter().any(|cell| cell.column_id == column
        && cell.item_id == item
        && cell.value == CellValue::Rating(None)));
    let save = |revision, value: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Rating(value.map(str::to_owned)),
            },
        )
    };
    let first_clear = save(1, None).unwrap();
    assert_eq!(
        (first_clear.revision, first_clear.value.clone()),
        (2, CellValue::Rating(None))
    );
    assert_eq!(save(1, None).unwrap(), first_clear);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let selected = save(1, Some("+003.0")).unwrap();
    assert_eq!(
        (selected.revision, selected.value.clone()),
        (3, CellValue::Rating(Some("3.0".into())))
    );
    assert_eq!(selected.value.rating_stars(), Some(3));
    assert_eq!(save(1, Some("3.0")).unwrap(), selected);
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 3);
    assert!(
        history
            .iter()
            .any(|entry| entry.field == "Rating" && entry.after == "3.0")
    );
    let status = initial.columns[0].id;
    let accepted_before_rule = c.read_columns(SELECTED).unwrap();
    let rules_before = c.list_automation_rules(SELECTED, false, 0).unwrap();
    let mut recipe = SaveAutomationRule {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Accepted rating scale completes item".into(),
        enabled: true,
        definition: serde_json::from_value(serde_json::json!({
            "trigger":{"kind":"column_changed","column_id":column},
            "conditions":[{"column_id":column,"operator":"is","value":"3.00"}],
            "actions":[{"kind":"change_status","column_id":status,"value":"done"}]
        }))
        .unwrap(),
    };
    // The source exposes no Rating choices for value-sensitive conditions.
    assert_eq!(
        c.save_automation_rule(SELECTED, &recipe),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.list_automation_rules(SELECTED, false, 0).unwrap(),
        rules_before
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted_before_rule);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    recipe.definition.conditions[0].operator = AutomationConditionOperator::IsNotEmpty;
    recipe.definition.conditions[0].value = None;
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let scaled = save(1, Some("3.00")).unwrap();
    assert_eq!(
        (scaled.revision, scaled.value.clone()),
        (4, CellValue::Rating(Some("3.00".into())))
    );
    let read = c.read_columns(SELECTED).unwrap();
    let durable = read
        .cells
        .iter()
        .find(|cell| cell.column_id == column && cell.item_id == item)
        .unwrap();
    assert_eq!(
        (durable.revision, durable.value.clone()),
        (4, CellValue::Rating(Some("3.0".into())))
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.item_id == item
                && cell.revision == scaled.revision
                && cell.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs
        .runs
        .iter()
        .find(|run| run.rule_id == recipe.id)
        .unwrap();
    assert_eq!(run.item_revision, scaled.revision);
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(snapshot["trigger"]["before"], serde_json::json!(["3.0"]));
    assert_eq!(snapshot["trigger"]["after"], serde_json::json!(["3.00"]));
    let after_effect = c.item_activity(SELECTED, item).unwrap();
    let added: Vec<_> = after_effect
        .iter()
        .filter(|entry| !history.iter().any(|before| before.id == entry.id))
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(
        (
            &*added[0].field,
            &*added[0].before,
            &*added[0].after,
            added[0].revision
        ),
        ("Status", "", "Done", scaled.revision)
    );
    let history = after_effect;
    assert_eq!(save(1, Some("3.00")).unwrap().revision, 5);
    assert_eq!(save(1, Some("3.0")).unwrap().revision, 5);
    assert_eq!(c.read_main_table_item(SELECTED, item).unwrap().revision, 5);
    for value in ["0", "6", "-1", "2.5"] {
        assert_eq!(
            save(1, Some(value)),
            Err(EditError::InvalidDraft),
            "{value}"
        );
    }
    assert_eq!(save(1, Some("1e0")), Err(EditError::NumberFormat));
    assert_eq!(
        save(1, Some("1.00000000000000000000000000001")),
        Err(EditError::NumberInexact)
    );
    assert_eq!(save(6, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Number(Some("3".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Rating(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (6, CellValue::Rating(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(
        fresh.read_columns(SELECTED).unwrap(),
        c.read_columns(SELECTED).unwrap()
    );
    assert!(
        fresh
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&cleared)
    );
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(save(1, Some("1")), Err(EditError::PermissionDenied));
}

#[test]
fn typed_hour_preserves_minutes_null_noops_history_effects_and_atomic_reopen() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Hour".into(),
        kind: ColumnKind::Hour,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    assert!(
        c.create_column(SELECTED, &input)
            .unwrap()
            .columns
            .iter()
            .any(|v| v.id == column && v.kind == ColumnKind::Hour)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, value: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Hour(value.map(str::to_owned)),
            },
        )
    };
    let empty = save(1, None).unwrap();
    assert_eq!(
        (empty.revision, empty.value.clone()),
        (2, CellValue::Hour(None))
    );
    assert_eq!(save(1, None).unwrap(), empty);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let first = save(1, Some("13:15")).unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (3, CellValue::Hour(Some("13:15".into())))
    );
    assert_eq!(save(1, Some("13:15")).unwrap(), first);
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let definition = catalog
        .columns
        .iter()
        .find(|v| v.id == column.to_string())
        .unwrap();
    assert_eq!(definition.kind, "hour");
    assert!(definition.choices.is_empty());
    let status = initial.columns[0].id;
    let recipe = SaveAutomationRule { id:format!("custom-{}",uuid::Uuid::new_v4().simple()),expected_revision:0,name:"Hour completes item".into(),enabled:true,
        definition:serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":column},"conditions":[{"column_id":column,"operator":"is_not_empty"}],"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let last = save(1, Some("23:59")).unwrap();
    assert_eq!(
        (last.revision, last.value.clone()),
        (4, CellValue::Hour(Some("23:59".into())))
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|v| v.item_id == item && v.revision == 4 && v.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs.runs.iter().find(|v| v.rule_id == recipe.id).unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(snapshot["trigger"]["before"], serde_json::json!(["13:15"]));
    assert_eq!(snapshot["trigger"]["after"], serde_json::json!(["23:59"]));
    assert_eq!(run.item_revision, 4);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 5);
    for raw in [
        "",
        "0:00",
        "24:00",
        "23:60",
        "12:00:00",
        " 12:00",
        "12:00 ",
        "ï¼‘ï¼’:ï¼ï¼",
        "12:00\n",
    ] {
        assert_eq!(save(1, Some(raw)), Err(EditError::HourFormat), "{raw:?}");
    }
    assert_eq!(
        save(1, Some(&"1".repeat(100_001))),
        Err(EditError::HourFormat)
    );
    assert_eq!(save(0, None), Err(EditError::Conflict));
    assert_eq!(save(5, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("12:00".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Hour(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::Hour(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 6);
    assert!(
        history
            .iter()
            .any(|v| v.revision == 5 && v.before == "23:59" && v.after.is_empty())
    );
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> '11:11')")
        .unwrap();
    assert!(save(1, Some("11:11")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(save(1, Some("00:00")), Err(EditError::PermissionDenied));
}

#[test]
fn typed_country_pair_preserves_code_name_events_errors_and_atomic_reopen() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CountryValue, CreateColumn, EditClient, EditError,
        SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Country".into(),
        kind: ColumnKind::Country,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    assert!(
        c.create_column(SELECTED, &input)
            .unwrap()
            .columns
            .iter()
            .any(|v| v.id == column && v.kind == ColumnKind::Country)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, value: Option<CountryValue>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Country(value),
            },
        )
    };
    let empty = save(1, None).unwrap();
    assert_eq!(
        (empty.revision, empty.value.clone()),
        (2, CellValue::Country(None))
    );
    assert_eq!(save(1, None).unwrap(), empty);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let first = save(1, Some(CountryValue::new("AU".into(), "Australia".into()))).unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (
            3,
            CellValue::Country(Some(CountryValue::new("AU".into(), "Australia".into())))
        )
    );
    assert_eq!(
        save(1, Some(CountryValue::new("AU".into(), "Australia".into()))).unwrap(),
        first
    );
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let definition = catalog
        .columns
        .iter()
        .find(|v| v.id == column.to_string())
        .unwrap();
    assert_eq!(definition.kind, "country");
    assert!(definition.choices.is_empty());
    let status = initial.columns[0].id;
    let recipe = SaveAutomationRule { id:format!("custom-{}",uuid::Uuid::new_v4().simple()),expected_revision:0,name:"Country completes item".into(),enabled:true,
        definition:serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":column},"conditions":[{"column_id":column,"operator":"is_not_empty"}],"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let last = save(
        1,
        Some(CountryValue::new("GB".into(), "United Kingdom".into())),
    )
    .unwrap();
    assert_eq!(
        (last.revision, last.value.clone()),
        (
            4,
            CellValue::Country(Some(CountryValue::new(
                "GB".into(),
                "United Kingdom".into()
            )))
        )
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|v| v.item_id == item && v.revision == 4 && v.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs.runs.iter().find(|v| v.rule_id == recipe.id).unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(
        snapshot["trigger"]["before"],
        serde_json::json!(["AU", "Australia"])
    );
    assert_eq!(
        snapshot["trigger"]["after"],
        serde_json::json!(["GB", "United Kingdom"])
    );
    assert_eq!(run.item_revision, 4);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 7);
    for value in [
        CountryValue::new("au".into(), "Australia".into()),
        CountryValue::new("A".into(), "Australia".into()),
        CountryValue::new("AUS".into(), "Australia".into()),
        CountryValue::new("A1".into(), "Australia".into()),
        CountryValue::new("AU".into(), String::new()),
        CountryValue::new("AU".into(), "   ".into()),
        CountryValue::new("AU".into(), "x".repeat(161)),
    ] {
        assert_eq!(
            save(1, Some(value.clone())),
            Err(EditError::CountryFormat),
            "{value:?}"
        );
    }
    assert_eq!(save(0, None), Err(EditError::Conflict));
    assert_eq!(save(5, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("AU".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Country(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::Country(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 9);
    assert!(
        history
            .iter()
            .any(|v| v.revision == 5 && v.before == "GB" && v.after.is_empty())
    );
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'FR')")
        .unwrap();
    assert!(save(1, Some(CountryValue::new("FR".into(), "France".into()))).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        save(1, Some(CountryValue::new("AU".into(), "Australia".into()))),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_week_preserves_monday_keys_events_and_atomic_reopen() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Week".into(),
        kind: ColumnKind::Week,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    assert!(
        c.create_column(SELECTED, &input)
            .unwrap()
            .columns
            .iter()
            .any(|v| v.id == column && v.kind == ColumnKind::Week)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, value: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Week(value.map(str::to_owned)),
            },
        )
    };
    let empty = save(1, None).unwrap();
    assert_eq!(
        (empty.revision, empty.value.clone()),
        (2, CellValue::Week(None))
    );
    assert_eq!(save(1, None).unwrap(), empty);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let first = save(1, Some("2026-11-30")).unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (3, CellValue::Week(Some("2026-11-30".into())))
    );
    assert_eq!(save(1, Some("2026-11-30")).unwrap(), first);
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let definition = catalog
        .columns
        .iter()
        .find(|v| v.id == column.to_string())
        .unwrap();
    assert_eq!(definition.kind, "week");
    assert!(definition.choices.is_empty());
    let status = initial.columns[0].id;
    let recipe = SaveAutomationRule { id:format!("custom-{}",uuid::Uuid::new_v4().simple()),expected_revision:0,name:"Week completes item".into(),enabled:true,
        definition:serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":column},"conditions":[{"column_id":column,"operator":"is_not_empty"}],"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let last = save(1, Some("2026-12-07")).unwrap();
    assert_eq!(
        (last.revision, last.value.clone()),
        (4, CellValue::Week(Some("2026-12-07".into())))
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|v| v.item_id == item && v.revision == 4 && v.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs.runs.iter().find(|v| v.rule_id == recipe.id).unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(
        snapshot["trigger"]["before"],
        serde_json::json!(["2026-11-30"])
    );
    assert_eq!(
        snapshot["trigger"]["after"],
        serde_json::json!(["2026-12-07"])
    );
    assert_eq!(run.item_revision, 4);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 5);
    for value in ["2026-12-01", "2026-11-29", "2026-12-06"] {
        assert_eq!(save(1, Some(value)), Err(EditError::WeekStart), "{value}");
    }
    for value in ["2026-02-30", "2026-11-30T00:00", "", "30-11-2026"] {
        assert_eq!(
            save(1, Some(value)),
            Err(EditError::InvalidDraft),
            "{value}"
        );
    }
    assert_eq!(save(0, None), Err(EditError::Conflict));
    assert_eq!(save(5, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("2026-11-30".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Week(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::Week(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 6);
    assert!(
        history
            .iter()
            .any(|v| v.revision == 5 && v.before == "2026-12-07" && v.after.is_empty())
    );
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> '2030-01-07')")
        .unwrap();
    assert!(save(1, Some("2030-01-07")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        save(1, Some("2026-11-30")),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_phone_pair_preserves_raw_country_events_errors_and_atomic_reopen() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, PhoneValue,
        SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Phone".into(),
        kind: ColumnKind::Phone,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    assert!(
        c.create_column(SELECTED, &input)
            .unwrap()
            .columns
            .iter()
            .any(|v| v.id == column && v.kind == ColumnKind::Phone)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, number: Option<&str>, country: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Phone(
                    number.map(|v| PhoneValue::new(v.into(), country.map(str::to_owned))),
                ),
            },
        )
    };
    let clear = save(1, None, None).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Phone(None))
    );
    assert_eq!(save(1, None, None).unwrap(), clear);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let number = "  +61 (0)7 5550 0100 #*  ";
    let first = save(1, Some(number), Some("AU")).unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (
            3,
            CellValue::Phone(Some(PhoneValue::new(number.into(), Some("AU".into()))))
        )
    );
    assert_eq!(save(1, Some(number), Some("AU")).unwrap(), first);
    let no_country = save(1, Some(number), None).unwrap();
    assert_eq!(no_country.revision, 4);
    assert_eq!(save(1, Some(number), None).unwrap(), no_country);
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 5);
    assert!(
        history
            .iter()
            .any(|v| v.revision == 4 && v.before == "AU" && v.after.is_empty())
    );
    let status = initial.columns[0].id;
    let recipe = SaveAutomationRule { id:format!("custom-{}",uuid::Uuid::new_v4().simple()),expected_revision:0,name:"Phone country completes item".into(),enabled:true,
        definition:serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":column},"conditions":[{"column_id":column,"operator":"is_not_empty"}],"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let definition = catalog
        .columns
        .iter()
        .find(|v| v.id == column.to_string())
        .unwrap();
    assert_eq!(definition.kind, "phone");
    assert!(definition.choices.is_empty());
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let paired = save(1, Some(number), Some("ZZ")).unwrap();
    assert_eq!(paired.revision, 5); // Country is lexical, not an ISO-country lookup.
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|v| v.item_id == item && v.revision == 5 && v.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs.runs.iter().find(|v| v.rule_id == recipe.id).unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(snapshot["trigger"]["before"], serde_json::json!([number]));
    assert_eq!(
        snapshot["trigger"]["after"],
        serde_json::json!([number, "ZZ"])
    );
    assert_eq!(run.item_revision, 5);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    for raw in ["", "plain", "ï¼‘ï¼’", "1\n", "1\t", "1\u{0085}"] {
        assert_eq!(
            save(1, Some(raw), None),
            Err(EditError::PhoneFormat),
            "{raw:?}"
        );
    }
    for country in ["", "au", "A", "A1", " AU ", "ðŸ˜€"] {
        assert_eq!(
            save(1, Some(number), Some(country)),
            Err(EditError::PhoneCountry),
            "{country:?}"
        );
    }
    let long = "1".repeat(100_001);
    assert_eq!(save(1, Some(&long), None), Err(EditError::TextLimit));
    assert_eq!(
        save(1, Some(number), Some(&"A".repeat(1001))),
        Err(EditError::LinkFormat)
    );
    assert_eq!(
        save(1, Some(&long), Some("bad")),
        Err(EditError::PhoneCountry)
    );
    assert_eq!(
        save(1, Some("bad"), Some(&"A".repeat(1001))),
        Err(EditError::PhoneFormat)
    );
    assert_eq!(save(0, None, None), Err(EditError::Conflict));
    assert_eq!(save(6, None, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some(number.into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Phone(None)
            }
        ),
        Err(EditError::Missing)
    );
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'phone-rollback1')")
        .unwrap();
    assert!(save(1, Some("phone-rollback1"), Some("AU")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let second = uuid::Uuid::from_u128(73);
    let unusual = c
        .save_cell(
            SELECTED,
            column,
            second,
            &CellEdit {
                revision: 1,
                value: CellValue::Phone(Some(PhoneValue::new("1ðŸ˜€ letters / ()".into(), None))),
            },
        )
        .unwrap();
    assert_eq!(unusual.value.content(), Some("1ðŸ˜€ letters / ()"));
    let accepted = c.read_columns(SELECTED).unwrap();
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        save(1, Some(number), None),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_email_pair_keeps_nullable_labels_exact_events_errors_and_atomic_reopen() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, EmailValue,
        SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Email".into(),
        kind: ColumnKind::Email,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    assert!(
        c.create_column(SELECTED, &input)
            .unwrap()
            .columns
            .iter()
            .any(|v| v.id == column && v.kind == ColumnKind::Email)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, address: Option<&str>, label: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Email(
                    address.map(|v| EmailValue::new(v.into(), label.map(str::to_owned))),
                ),
            },
        )
    };
    let clear = save(1, None, None).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Email(None))
    );
    assert_eq!(save(1, None, None).unwrap(), clear);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let address = "Review+Tag@Example.INVALID";
    let first = save(1, Some(address), None).unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (
            3,
            CellValue::Email(Some(EmailValue::new(address.into(), None)))
        )
    );
    assert_eq!(save(1, Some(address), None).unwrap(), first);
    let empty = save(1, Some(address), Some("")).unwrap();
    assert_eq!(
        (empty.revision, empty.value.clone()),
        (
            4,
            CellValue::Email(Some(EmailValue::new(address.into(), Some(String::new()))))
        )
    );
    assert_eq!(save(1, Some(address), Some("")).unwrap(), empty);
    let no_label = save(1, Some(address), None).unwrap();
    assert_eq!(no_label.revision, 5);
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 5);
    assert_eq!(
        history
            .iter()
            .filter(|v| [4, 5].contains(&v.revision) && v.before.is_empty() && v.after.is_empty())
            .count(),
        2
    );
    let status = initial.columns[0].id;
    let recipe = SaveAutomationRule { id: format!("custom-{}", uuid::Uuid::new_v4().simple()), expected_revision: 0, name: "Email label completes item".into(), enabled: true,
        definition: serde_json::from_value(serde_json::json!({"trigger":{"kind":"column_changed","column_id":column},"conditions":[{"column_id":column,"operator":"is_not_empty"}],"actions":[{"kind":"change_status","column_id":status,"value":"done"}]})).unwrap() };
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let definition = catalog
        .columns
        .iter()
        .find(|v| v.id == column.to_string())
        .unwrap();
    assert_eq!(definition.kind, "email");
    assert!(definition.choices.is_empty());
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let label = "  Mail reference\tðŸ˜€  ";
    let labeled = save(1, Some(address), Some(label)).unwrap();
    assert_eq!(
        (labeled.revision, labeled.value.clone()),
        (
            6,
            CellValue::Email(Some(EmailValue::new(address.into(), Some(label.into()))))
        )
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|v| v.item_id == item && v.revision == 6 && v.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs.runs.iter().find(|v| v.rule_id == recipe.id).unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(snapshot["trigger"]["before"], serde_json::json!([address]));
    assert_eq!(
        snapshot["trigger"]["after"],
        serde_json::json!([address, label])
    );
    assert_eq!(run.item_revision, 6);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    for raw in [
        "",
        "plain",
        " a@b",
        "a..b@c",
        "a@b..c",
        "e\u{0301}@example.invalid",
        "\"a\r\nb\"@h",
    ] {
        assert_eq!(
            save(1, Some(raw), None),
            Err(EditError::EmailFormat),
            "{raw:?}"
        );
    }
    let long = format!("{}@b", "a".repeat(99_999));
    assert_eq!(save(1, Some(&long), None), Err(EditError::TextLimit));
    assert_eq!(
        save(1, Some(address), Some(&"x".repeat(1001))),
        Err(EditError::LinkFormat)
    );
    assert_eq!(
        save(1, Some(&long), Some(&"x".repeat(1001))),
        Err(EditError::LinkFormat)
    );
    assert_eq!(
        save(1, Some("bad"), Some(&"x".repeat(1001))),
        Err(EditError::EmailFormat)
    );
    assert_eq!(save(0, None, None), Err(EditError::Conflict));
    assert_eq!(save(7, None, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some(address.into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Email(None)
            }
        ),
        Err(EditError::Missing)
    );
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'email-rollback')")
        .unwrap();
    assert!(save(1, Some("rollback@example.invalid"), Some("email-rollback")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let second = uuid::Uuid::from_u128(73);
    let unusual = c
        .save_cell(
            SELECTED,
            column,
            second,
            &CellEdit {
                revision: 1,
                value: CellValue::Email(Some(EmailValue::new("\"a b\"@[x y]".into(), None))),
            },
        )
        .unwrap();
    assert_eq!(unusual.value.content(), Some("\"a b\"@[x y]"));
    let accepted = c.read_columns(SELECTED).unwrap();
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        save(1, Some(address), None),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_link_pairs_preserve_raw_fields_noops_activity_events_and_atomic_reopen() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, CreateColumn, EditClient, EditError, LinkValue,
        SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Link".into(),
        kind: ColumnKind::Link,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    assert!(
        created
            .columns
            .iter()
            .any(|v| v.id == column && v.kind == ColumnKind::Link)
    );
    let item = uuid::Uuid::from_u128(61);
    let save = |revision, url: Option<&str>, label: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Link(
                    url.map(|url| LinkValue::new(url.into(), label.map(str::to_owned))),
                ),
            },
        )
    };
    let clear = save(1, None, None).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Link(None))
    );
    assert_eq!(save(1, None, None).unwrap(), clear);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let url = "  JAVASCRIPT:alert(1)\t";
    let first = save(1, Some(url), None).unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (3, CellValue::Link(Some(LinkValue::new(url.into(), None))))
    );
    assert_eq!(first.value.content(), Some(url));
    assert_eq!(save(1, Some(url), Some("")).unwrap(), first);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 3);
    let url = " https://Example.invalid/Exact?A=1&b=2 \t";
    let changed = save(1, Some(url), Some("")).unwrap();
    assert_eq!(changed.revision, 4);
    assert_eq!(
        changed.value,
        CellValue::Link(Some(LinkValue::new(url.into(), Some(String::new()))))
    );
    let history = c.item_activity(SELECTED, item).unwrap();
    let entries: Vec<_> = history.iter().filter(|v| v.revision == 4).collect();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .any(|v| v.before.is_empty() && v.after.is_empty())
    );
    assert_eq!(save(1, Some(url), None).unwrap(), changed);
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let definition = catalog
        .columns
        .iter()
        .find(|v| v.id == column.to_string())
        .unwrap();
    assert_eq!(definition.kind, "link");
    assert!(definition.choices.is_empty());
    let status = initial.columns[0].id;
    let recipe = SaveAutomationRule {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Link label completes item".into(),
        enabled: true,
        definition: serde_json::from_value(serde_json::json!({
            "trigger":{"kind":"column_changed","column_id":column},
            "conditions":[{"column_id":column,"operator":"is_not_empty"}],
            "actions":[{"kind":"change_status","column_id":status,"value":"done"}]
        }))
        .unwrap(),
    };
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let label = "  Label\t\r\nðŸ˜€  ";
    let labeled = save(1, Some(url), Some(label)).unwrap();
    assert_eq!(
        (labeled.revision, labeled.value.clone()),
        (
            5,
            CellValue::Link(Some(LinkValue::new(url.into(), Some(label.into()))))
        )
    );
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|v| v.item_id == item && v.revision == 5 && v.value.as_deref() == Some("done"))
    );
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs.runs.iter().find(|v| v.rule_id == recipe.id).unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(snapshot["trigger"]["before"], serde_json::json!([url, ""]));
    assert_eq!(
        snapshot["trigger"]["after"],
        serde_json::json!([url, label])
    );
    assert_eq!(run.item_revision, labeled.revision);
    let accepted = c.read_columns(SELECTED).unwrap();
    let history = c.item_activity(SELECTED, item).unwrap();
    assert!(accepted.cells.contains(&labeled));
    assert_eq!(
        history
            .iter()
            .filter(|v| v.revision == 5 && v.field == "Link")
            .count(),
        1
    );
    for (url, label) in [
        (String::new(), None),
        (" \t\u{0085}\u{3000}".into(), None),
        ("x".repeat(8193), None),
        ("x".into(), Some("ðŸ˜€".repeat(501))),
    ] {
        assert_eq!(
            save(1, Some(&url), label.as_deref()),
            Err(EditError::LinkFormat)
        );
    }
    assert_eq!(save(0, None, None), Err(EditError::Conflict));
    assert_eq!(save(6, None, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("x".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Link(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> 'rollback-link-label')")
        .unwrap();
    assert!(
        save(
            1,
            Some("https://rollback.invalid"),
            Some("rollback-link-label")
        )
        .is_err()
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(
        save(1, Some("https://example.invalid"), None),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_color_picker_preserves_case_events_history_and_atomic_reopened_values() {
    use boardcraft_client::{
        AutomationConditionOperator, CellEdit, CellValue, ColumnKind, CreateColumn, EditClient,
        EditError, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let column = uuid::Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Color picker".into(),
        kind: ColumnKind::ColorPicker,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column
                && definition.kind == ColumnKind::ColorPicker
                && definition.width == 160)
    );
    let item = uuid::Uuid::from_u128(61);
    assert!(created.cells.iter().any(|cell| cell.column_id == column
        && cell.item_id == item
        && cell.value == CellValue::ColorPicker(None)));
    let save = |revision, value: Option<&str>| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::ColorPicker(value.map(str::to_owned)),
            },
        )
    };
    let first_clear = save(1, None).unwrap();
    assert_eq!(
        (first_clear.revision, first_clear.value.clone()),
        (2, CellValue::ColorPicker(None))
    );
    assert_eq!(save(1, None).unwrap(), first_clear);
    assert_eq!(c.item_activity(SELECTED, item).unwrap().len(), 2);
    let mixed = save(1, Some("#aBcDeF")).unwrap();
    assert_eq!(
        (mixed.revision, mixed.value.clone()),
        (3, CellValue::ColorPicker(Some("#aBcDeF".into())))
    );
    assert_eq!(mixed.value.color_hex(), Some("#aBcDeF"));
    assert_eq!(save(1, Some("#aBcDeF")).unwrap(), mixed);
    let catalog = c.automation_catalog(SELECTED).unwrap();
    let color = catalog
        .columns
        .iter()
        .find(|definition| definition.id == column.to_string())
        .unwrap();
    assert_eq!(color.kind, "colorpicker");
    assert!(color.choices.is_empty());
    let status = initial.columns[0].id;
    let mut recipe = SaveAutomationRule {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Changed color completes item".into(),
        enabled: true,
        definition: serde_json::from_value(serde_json::json!({
            "trigger":{"kind":"column_changed","column_id":column},
            "conditions":[{"column_id":column,"operator":"is","value":"#abcdef"}],
            "actions":[{"kind":"change_status","column_id":status,"value":"done"}]
        }))
        .unwrap(),
    };
    let rules = c.list_automation_rules(SELECTED, false, 0).unwrap();
    assert_eq!(
        c.save_automation_rule(SELECTED, &recipe),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(c.list_automation_rules(SELECTED, false, 0).unwrap(), rules);
    recipe.definition.conditions[0].operator = AutomationConditionOperator::IsNotEmpty;
    recipe.definition.conditions[0].value = None;
    c.save_automation_rule(SELECTED, &recipe).unwrap();
    let lower = save(1, Some("#abcdef")).unwrap();
    assert_eq!(
        (lower.revision, lower.value.clone()),
        (4, CellValue::ColorPicker(Some("#abcdef".into())))
    );
    assert!(c.read_columns(SELECTED).unwrap().cells.contains(&lower));
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.item_id == item
                && cell.revision == lower.revision
                && cell.value.as_deref() == Some("done"))
    );
    let history = c.item_activity(SELECTED, item).unwrap();
    assert!(history.iter().any(|entry| entry.field == "Color picker"
        && entry.before == "#aBcDeF"
        && entry.after == "#abcdef"
        && entry.revision == 4));
    let runs = c.automation_history(SELECTED, None, 0).unwrap();
    let run = runs
        .runs
        .iter()
        .find(|run| run.rule_id == recipe.id)
        .unwrap();
    assert_eq!(run.item_revision, lower.revision);
    let snapshot: serde_json::Value = serde_json::from_str(&run.trigger_snapshot).unwrap();
    assert_eq!(
        snapshot["trigger"]["before"],
        serde_json::json!(["#aBcDeF"])
    );
    assert_eq!(snapshot["trigger"]["after"], serde_json::json!(["#abcdef"]));
    assert_eq!(save(1, Some("#abcdef")).unwrap(), lower);
    for value in [
        "",
        "#fff",
        "abcdef",
        "#12345678",
        " #abcdef",
        "#abcdef ",
        "#ï¼‘ï¼’ï¼“ï¼¡ï¼¢ï¼£",
        "#G00000",
    ] {
        assert_eq!(
            save(1, Some(value)),
            Err(EditError::InvalidDraft),
            "{value}"
        );
    }
    assert_eq!(save(0, None), Err(EditError::Conflict));
    assert_eq!(save(5, None), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("#123456".into()))
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::ColorPicker(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    let second = uuid::Uuid::from_u128(73);
    let first_value = c
        .save_cell(
            SELECTED,
            column,
            second,
            &CellEdit {
                revision: 1,
                value: CellValue::ColorPicker(Some("#FF0000".into())),
            },
        )
        .unwrap();
    assert_eq!(
        first_value.value,
        CellValue::ColorPicker(Some("#FF0000".into()))
    );
    assert_eq!(
        c.item_activity(SELECTED, second)
            .unwrap()
            .iter()
            .filter(|entry| entry.field == "Color picker")
            .count(),
        3
    );
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::ColorPicker(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    let accepted = c.read_columns(SELECTED).unwrap();
    let activity = c.item_activity(SELECTED, item).unwrap();
    f.connect()
        .batch_execute("ALTER TABLE item_activity ADD CHECK (after_value <> '#ff00ff')")
        .unwrap();
    assert!(save(1, Some("#ff00ff")).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), activity);
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), activity);
    s.membership(&f, false);
    assert_eq!(
        fresh.read_columns(SELECTED),
        Err(EditError::PermissionDenied)
    );
    assert_eq!(save(1, Some("#123456")), Err(EditError::PermissionDenied));
}

#[test]
fn typed_checkbox_columns_keep_false_null_history_and_atomic_effects_after_reopen() {
    use boardcraft_client::{
        AutomationAction, AutomationActionKind, AutomationCondition, AutomationConditionOperator,
        AutomationDefinition, AutomationTrigger, AutomationTriggerKind, CellEdit, CellValue,
        ColumnKind, CreateColumn, EditClient, EditError, NameEdit, SaveAutomationRule,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let status = initial.columns[0].id;
    let column = uuid::Uuid::new_v4();
    let item = uuid::Uuid::from_u128(61);
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "  Checkbox  ".into(),
        kind: ColumnKind::Checkbox,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    assert_eq!(c.create_column(SELECTED, &input).unwrap(), created);
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column
                && definition.title == "Checkbox"
                && definition.kind == ColumnKind::Checkbox
                && definition.width == 160
                && definition.revision == 1)
    );
    assert!(
        created
            .cells
            .iter()
            .filter(|cell| cell.column_id == column)
            .all(|cell| cell.value == CellValue::Checkbox(None) && cell.revision == 1)
    );
    let save = |revision, value| {
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision,
                value: CellValue::Checkbox(value),
            },
        )
    };
    assert_eq!(save(1, None).unwrap().revision, 2);
    assert_eq!(save(1, None).unwrap().revision, 2);
    let first_clear = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(first_clear.len(), 2);
    assert_ne!(first_clear[0].id, first_clear[1].id);
    assert!(first_clear.iter().all(|entry| entry.revision == 2
        && entry.field == "Checkbox"
        && entry.before.is_empty()
        && entry.after == "[]"));
    assert_eq!(save(0, Some(true)), Err(EditError::Conflict));
    assert_eq!(save(3, Some(true)), Err(EditError::Conflict));
    assert_eq!(
        c.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Number(None),
            }
        ),
        Err(EditError::InvalidDraft)
    );
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Checkbox(None),
            }
        ),
        Err(EditError::Missing)
    );
    let sibling = uuid::Uuid::from_u128(73);
    let first_false = c
        .save_cell(
            SELECTED,
            column,
            sibling,
            &CellEdit {
                revision: 1,
                value: CellValue::Checkbox(Some(false)),
            },
        )
        .unwrap();
    assert_eq!(
        (first_false.revision, first_false.value),
        (2, CellValue::Checkbox(Some(false)))
    );
    let false_history = c.item_activity(SELECTED, sibling).unwrap();
    assert_eq!(false_history.len(), 3);
    assert_eq!(
        false_history
            .iter()
            .filter(|entry| entry.after == "[]")
            .count(),
        2
    );
    assert!(
        false_history
            .iter()
            .any(|entry| entry.before.is_empty() && entry.after == "False")
    );

    let catalog = c.automation_catalog(SELECTED).unwrap();
    let checkbox = catalog
        .columns
        .iter()
        .find(|entry| entry.id == column.to_string())
        .unwrap();
    assert_eq!(checkbox.kind, "checkbox");
    assert!(
        checkbox
            .choices
            .iter()
            .any(|choice| choice.value == "true" && choice.name == "checked")
    );
    assert!(
        checkbox
            .choices
            .iter()
            .any(|choice| choice.value == "false" && choice.name == "unchecked")
    );
    let rule = SaveAutomationRule {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Checked completes item".into(),
        enabled: true,
        definition: AutomationDefinition {
            trigger: AutomationTrigger {
                kind: AutomationTriggerKind::ColumnChanged,
                column_id: Some(column.to_string()),
                value: Some("true".into()),
                previous_value: None,
            },
            conditions: vec![AutomationCondition {
                column_id: column.to_string(),
                operator: AutomationConditionOperator::Is,
                value: Some("true".into()),
            }],
            conditions_mode: Default::default(),
            action_groups: Vec::new(),
            actions: vec![AutomationAction {
                kind: AutomationActionKind::ChangeStatus,
                column_id: Some(status.to_string()),
                value: Some("done".into()),
                person_ids: Vec::new(),
                days: 0,
                recipient: None,
                title: None,
                message: None,
                date_basis: None,
            }],
        },
    };
    c.save_automation_rule(SELECTED, &rule).unwrap();
    let mut false_rule = rule.clone();
    false_rule.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    false_rule.name = "Unchecked is stuck".into();
    false_rule.definition.trigger.value = Some("false".into());
    false_rule.definition.conditions[0].value = Some("false".into());
    false_rule.definition.actions[0].value = Some("stuck".into());
    c.save_automation_rule(SELECTED, &false_rule).unwrap();
    let checked = save(1, Some(true)).unwrap();
    assert_eq!(
        (checked.revision, checked.value.clone()),
        (3, CellValue::Checkbox(Some(true)))
    );
    assert_eq!(save(1, Some(true)).unwrap(), checked);
    assert!(
        c.read_status(SELECTED)
            .unwrap()
            .cells
            .iter()
            .any(|cell| cell.item_id == item
                && cell.revision == 3
                && cell.value.as_deref() == Some("done"))
    );
    let checked_history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(checked_history.len(), 4);
    assert!(checked_history.iter().any(|entry| entry.field == "Checkbox"
        && entry.revision == 3
        && entry.before.is_empty()
        && entry.after == "True"));
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        1
    );
    assert_eq!(
        c.rename_main_table_item(
            SELECTED,
            item,
            &NameEdit {
                title: "Ink checked".into(),
                revision: 3,
            }
        )
        .unwrap()
        .revision,
        4
    );
    assert_eq!(save(1, Some(true)).unwrap().revision, 4);
    let unchecked = save(1, Some(false)).unwrap();
    assert_eq!(
        (unchecked.revision, unchecked.value.clone()),
        (5, CellValue::Checkbox(Some(false)))
    );
    assert_eq!(save(1, Some(false)).unwrap(), unchecked);
    let cleared = save(1, None).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (6, CellValue::Checkbox(None))
    );
    assert_eq!(save(1, None).unwrap(), cleared);
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        2
    );
    assert_eq!(save(1, Some(false)).unwrap().revision, 7);
    let accepted = c.read_columns(SELECTED).unwrap();
    assert!(accepted.cells.iter().any(|cell| cell.column_id == column
        && cell.item_id == item
        && cell.revision == 7
        && cell.value == CellValue::Checkbox(Some(false))));
    let history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 9);
    assert!(history.iter().any(|entry| entry.field == "Checkbox"
        && entry.before == "True"
        && entry.after == "False"));
    assert!(history.iter().any(|entry| entry.field == "Checkbox"
        && entry.before == "False"
        && entry.after.is_empty()));
    f.connect().batch_execute("ALTER TABLE item_activity ADD CONSTRAINT checkbox_history_failure CHECK (after_value <> 'True') NOT VALID").unwrap();
    assert!(save(7, Some(true)).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        3
    );
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), history);
    s.membership(&f, false);
    assert_eq!(
        fresh.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 7,
                value: CellValue::Checkbox(Some(false)),
            }
        ),
        Err(EditError::PermissionDenied)
    );
}

#[test]
fn typed_date_columns_preserve_optional_seconds_history_effects_and_recovery() {
    use boardcraft_client::{
        AutomationAction, AutomationActionKind, AutomationCondition, AutomationConditionOperator,
        AutomationDefinition, AutomationTrigger, AutomationTriggerKind, CellEdit, CellValue,
        ColumnKind, CreateColumn, DateValue, EditClient, EditError, NameEdit, SaveAutomationRule,
        UserDateFormat, UserPresentation, UserTimeFormat, UserWeekStart,
    };
    use selection::{SELECTED, SIBLING, Selection};
    let f = fixture::Fixture::start();
    let s = Selection::new(&f);
    let c = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let initial = c.read_columns(SELECTED).unwrap();
    let today: String = f
        .connect()
        .query_one(
            "SELECT to_char(CURRENT_TIMESTAMP AT TIME ZONE 'Australia/Brisbane','YYYY-MM-DD')",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(
        initial.user_presentation,
        UserPresentation::default()
            .with_calendar_today(today.clone())
            .with_calendar_week_start(UserWeekStart::Monday)
    );
    assert_eq!(
        f.connect()
            .query_one(
                "SELECT count(*) FROM personal_users WHERE id=$1",
                &[&initial.actor_id]
            )
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    let peer_password = uuid::Uuid::new_v4().to_string();
    let peer = f.seed_account(
        "date-peer",
        &peer_password,
        boardcraft_account::Role::Member,
    );
    let mut db = f.connect();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
        &[&SELECTED, &peer],
    )
    .unwrap();
    db.execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1", &[&SELECTED,&peer]).unwrap();
    db.execute("INSERT INTO personal_users(id,revision,date_format,time_format) VALUES($1,9,'month_first','twelve_hour'),($2,3,'day_first','twenty_four_hour')", &[&initial.actor_id,&peer]).unwrap();
    let presentation =
        UserPresentation::new(9, UserDateFormat::MonthFirst, UserTimeFormat::TwelveHour)
            .with_calendar_today(today.clone())
            .with_calendar_week_start(UserWeekStart::Monday);
    assert_eq!(
        c.read_columns(SELECTED).unwrap().user_presentation,
        presentation
    );
    assert_eq!(
        c.read_columns(SIBLING).unwrap().user_presentation,
        presentation
    );
    let peer_token =
        boardcraft_account::sign_in(&f.schema.config, "date-peer", &peer_password).unwrap();
    let peer_client = EditClient::with_bearer(s.host.port, peer_token.encoded()).unwrap();
    let peer_read = peer_client.read_columns(SELECTED).unwrap();
    assert_eq!(peer_read.actor_id, peer);
    assert_eq!(
        peer_read.user_presentation,
        UserPresentation::new(3, UserDateFormat::DayFirst, UserTimeFormat::TwentyFourHour)
            .with_calendar_today(today.clone())
            .with_calendar_week_start(UserWeekStart::Monday)
    );
    assert_eq!(peer_read.cells, initial.cells);
    let column = uuid::Uuid::new_v4();
    let item = uuid::Uuid::from_u128(61);
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "  Date  ".into(),
        kind: ColumnKind::Date,
        position: 1,
        width: 160,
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
        c.create_column(SELECTED, &input),
        Err(EditError::PermissionDenied)
    );
    f.connect()
        .execute(
            "UPDATE accounts SET role='owner' WHERE username='reader'",
            &[],
        )
        .unwrap();
    let created = c.create_column(SELECTED, &input).unwrap();
    assert_eq!(created.user_presentation, presentation);
    assert_eq!(c.create_column(SELECTED, &input).unwrap(), created);
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column
                && definition.title == "Date"
                && definition.kind == ColumnKind::Date
                && definition.width == 160)
    );
    let value = |date: &str, time: Option<&str>| {
        CellValue::Date(Some(DateValue::new(date.into(), time.map(str::to_owned))))
    };
    let save = |revision, value| c.save_cell(SELECTED, column, item, &CellEdit { revision, value });
    assert_eq!(save(1, CellValue::Date(None)).unwrap().revision, 2);
    assert_eq!(save(1, CellValue::Date(None)).unwrap().revision, 2);
    let clear_history = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(clear_history.len(), 2);
    assert!(
        clear_history
            .iter()
            .all(|entry| entry.before.is_empty() && entry.after == "[]" && entry.revision == 2)
    );
    let day = save(1, value("2024-02-29", None)).unwrap();
    assert_eq!(
        (day.revision, day.value.clone()),
        (3, value("2024-02-29", None))
    );
    assert_eq!(save(1, value("2024-02-29", None)).unwrap(), day);
    let timed = save(1, value("2024-02-29", Some("07:15:06"))).unwrap();
    assert_eq!(
        (timed.revision, timed.value),
        (4, value("2024-02-29", Some("07:15:06")))
    );
    assert_eq!(
        c.rename_main_table_item(
            SELECTED,
            item,
            &NameEdit {
                title: "Ink dated".into(),
                revision: 4
            }
        )
        .unwrap()
        .revision,
        5
    );
    let seconds = save(1, value("2024-02-29", Some("07:15:07"))).unwrap();
    assert_eq!(
        (seconds.revision, seconds.value.clone()),
        (6, value("2024-02-29", Some("07:15:07")))
    );
    assert_eq!(
        save(5, value("2024-02-29", Some("07:15:07"))).unwrap(),
        seconds
    );
    let accepted = c.read_columns(SELECTED).unwrap();
    for (date, time, error) in [
        ("2023-02-29", None, EditError::InvalidDraft),
        ("0000-01-01", None, EditError::InvalidDraft),
        ("2024-02-29", Some("07:15"), EditError::InvalidDraft),
        ("2024-02-29", Some("07:15:07.1"), EditError::InvalidDraft),
        ("2024-02-29", Some("24:00:00"), EditError::InvalidDraft),
        ("1992-03-01", Some("02:30:00"), EditError::DateClock),
        ("0001-01-01", Some("00:00:00"), EditError::DateRange),
    ] {
        assert_eq!(save(1, value(date, time)), Err(error), "{date} {time:?}");
    }
    assert_eq!(save(0, CellValue::Date(None)), Err(EditError::Conflict));
    assert_eq!(save(7, CellValue::Date(None)), Err(EditError::Conflict));
    assert_eq!(save(1, CellValue::Text(None)), Err(EditError::InvalidDraft));
    assert_eq!(
        c.save_cell(
            SIBLING,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Date(None)
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 6);
    assert!(
        entries
            .iter()
            .any(|entry| entry.before == "07:15:06" && entry.after == "07:15:07")
    );
    let other = uuid::Uuid::from_u128(73);
    c.save_cell(
        SELECTED,
        column,
        other,
        &CellEdit {
            revision: 1,
            value: value("2023-06-14", Some("00:00:00")),
        },
    )
    .unwrap();
    let added = c.item_activity(SELECTED, other).unwrap();
    assert_eq!(added.len(), 4);
    assert_eq!(added.iter().filter(|entry| entry.after == "[]").count(), 2);
    assert!(added.iter().any(|entry| entry.after == "2023-06-14"));
    assert!(added.iter().any(|entry| entry.after == "00:00:00"));
    let rule = SaveAutomationRule {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Push selected date once".into(),
        enabled: true,
        definition: AutomationDefinition {
            trigger: AutomationTrigger {
                kind: AutomationTriggerKind::ColumnChanged,
                column_id: Some(column.to_string()),
                value: Some("2024-03-01".into()),
                previous_value: None,
            },
            conditions: vec![AutomationCondition {
                column_id: column.to_string(),
                operator: AutomationConditionOperator::Is,
                value: Some("2024-03-01".into()),
            }],
            conditions_mode: Default::default(),
            action_groups: Vec::new(),
            actions: vec![AutomationAction {
                kind: AutomationActionKind::PushDate,
                column_id: Some(column.to_string()),
                value: None,
                person_ids: Vec::new(),
                days: 1,
                recipient: None,
                title: None,
                message: None,
                date_basis: None,
            }],
        },
    };
    c.save_automation_rule(SELECTED, &rule).unwrap();
    let final_cell = save(1, value("2024-03-01", Some("07:15:08"))).unwrap();
    assert_eq!(
        (final_cell.revision, final_cell.value.clone()),
        (7, value("2024-03-02", Some("07:15:08")))
    );
    let accepted = c.read_columns(SELECTED).unwrap();
    assert!(accepted.cells.contains(&final_cell));
    let entries = c.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 8);
    assert!(entries.iter().any(|entry| entry.revision == 7
        && entry.before == "2024-02-29"
        && entry.after == "2024-03-02"));
    assert!(
        !entries
            .iter()
            .any(|entry| entry.revision == 7 && entry.after == "2024-03-01")
    );
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        1
    );
    f.connect().batch_execute("ALTER TABLE item_activity ADD CONSTRAINT date_history_failure CHECK(after_value <> '09:10:11') NOT VALID").unwrap();
    assert!(save(7, value("2024-03-01", Some("09:10:11"))).is_err());
    assert_eq!(c.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(c.item_activity(SELECTED, item).unwrap(), entries);
    assert_eq!(
        c.automation_history(SELECTED, None, 0).unwrap().runs.len(),
        1
    );
    let reopened = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let fresh = EditClient::with_bearer(reopened.port, s.token.encoded()).unwrap();
    assert_eq!(fresh.read_columns(SELECTED).unwrap(), accepted);
    assert_eq!(fresh.item_activity(SELECTED, item).unwrap(), entries);
    s.membership(&f, false);
    assert_eq!(
        fresh.save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 7,
                value: CellValue::Date(None)
            }
        ),
        Err(EditError::PermissionDenied)
    );
}

#[path = "fixture/create.rs"]
mod create;
#[path = "fixture/fold_checks.rs"]
mod fold_checks;
#[path = "fixture/grouped_entry.rs"]
mod grouped_entry;
#[path = "fixture/grouped_entry_checks.rs"]
mod grouped_entry_checks;
#[path = "fixture/native_archive.rs"]
mod native_archive;
#[path = "fixture/native_archive_checks.rs"]
mod native_archive_checks;
#[path = "fixture/selected_archive_checks.rs"]
mod selected_archive_checks;
#[test]
fn selected_root_archive_is_atomic_and_authorized() {
    selected_archive_checks::atomic_and_authorized();
}
#[test]
fn selected_root_trash_is_atomic_and_authorized() {
    selected_archive_checks::trash_atomic_and_authorized();
}
#[path = "fixture/native_group_fields.rs"]
mod native_group_fields;
#[path = "fixture/native_group_fields_checks.rs"]
mod native_group_fields_checks;
#[path = "fixture/native_group_order.rs"]
mod native_group_order;
#[path = "fixture/native_group_order_checks.rs"]
mod native_group_order_checks;
#[test]
fn native_group_order_checks_current_owner() {
    native_group_order_checks::current_owner();
}
#[path = "fixture/native_placement.rs"]
mod native_placement;
#[path = "fixture/native_placement_checks.rs"]
mod native_placement_checks;
#[path = "fixture/native_selection.rs"]
mod native_selection;

#[test]
fn native_single_root_placement_checks_access() {
    native_placement_checks::access();
}

#[test]
fn native_group_fields_check_current_owner() {
    native_group_fields_checks::current_owner();
}

#[test]
fn native_board_archive_checks_access_and_scope() {
    native_archive_checks::access_and_scope();
}
#[path = "fixture/native_selection_checks.rs"]
mod native_selection_checks;
#[path = "fixture/native_table.rs"]
mod native_table;
#[path = "fixture/native_table_checks.rs"]
mod native_table_checks;

#[test]
fn native_selection_move_checks_access_and_order() {
    native_selection_checks::access_and_order();
}

#[test]
fn native_grouped_item_entry_checks_current_access() {
    grouped_entry_checks::current_access();
}

#[test]
fn native_main_table_resolves_current_access() {
    native_table_checks::current_access();
}
#[path = "fixture/group_create.rs"]
mod group_create;
#[path = "fixture/group_create_checks.rs"]
mod group_create_checks;
#[path = "fixture/group_edit.rs"]
mod group_edit;
#[path = "fixture/group_edit_checks.rs"]
mod group_edit_checks;
#[path = "fixture/group_order_checks.rs"]
mod group_order_checks;

#[test]
fn web_group_collapse_checks_view_revision_and_scope() {
    fold_checks::scope();
}
#[test]
fn web_group_collapse_requires_write_access_and_commit() {
    fold_checks::access();
}
#[test]
fn web_group_collapse_and_native_expand_preserve_large_board_rows() {
    fold_checks::large_board();
}

#[test]
fn web_group_reorder_requires_current_owner() {
    group_order_checks::access();
}
#[test]
fn web_group_reorder_checks_active_permutation_and_commit() {
    group_order_checks::permutations();
}
#[test]
fn web_group_reorder_and_native_reversal_preserve_large_board_items() {
    group_order_checks::large_board();
}

#[test]
fn web_group_edit_requires_current_owner() {
    group_edit_checks::access();
}
#[test]
fn web_group_edit_checks_both_revisions_and_preserves_children() {
    group_edit_checks::edits();
}
#[test]
fn web_group_edit_reviews_stale_fields_on_a_large_board() {
    group_edit_checks::large_board();
}

#[test]
fn web_group_create_requires_current_owner() {
    group_create_checks::access();
}
#[test]
fn web_group_create_preserves_identity_and_order() {
    group_create_checks::round_trip();
}
#[test]
fn web_group_create_appends_an_empty_group_on_a_large_board() {
    group_create_checks::large_board();
}
#[path = "fixture/group_lifecycle_checks.rs"]
mod group_lifecycle_checks;
#[path = "fixture/lifecycle.rs"]
mod lifecycle;
#[path = "fixture/lifecycle_checks.rs"]
mod lifecycle_checks;

#[test]
fn web_group_lifecycle_requires_current_owner() {
    group_lifecycle_checks::access();
}
#[test]
fn web_group_lifecycle_preserves_children_and_order() {
    group_lifecycle_checks::round_trip();
}
#[test]
fn web_group_lifecycle_recovers_children_on_a_large_board() {
    group_lifecycle_checks::large_board_recovery();
}
#[path = "fixture/move_checks.rs"]
mod move_checks;
#[path = "fixture/move_state.rs"]
mod move_state;
#[path = "fixture/reorder_checks.rs"]
mod reorder_checks;
#[path = "fixture/reorder_state.rs"]
mod reorder_state;

#[test]
fn web_root_lifecycle_requires_current_owner() {
    lifecycle_checks::access();
}
#[test]
fn web_root_lifecycle_preserves_visibility_and_replay() {
    lifecycle_checks::replay();
    lifecycle_checks::migration();
}

#[test]
fn root_lifecycle_restores_an_item_beyond_the_legacy_full_table_limit() {
    lifecycle_checks::large_board_recovery();
}
#[path = "fixture/selection_move_checks.rs"]
mod selection_move_checks;

#[test]
fn web_selection_move_requires_current_access_and_valid_roots() {
    selection_move_checks::access();
}
#[test]
fn web_selection_move_is_atomic_and_replay_safe() {
    selection_move_checks::replay();
    selection_move_checks::migration();
}
#[test]
fn web_selection_move_appends_to_a_large_group() {
    selection_move_checks::large_board();
}

#[test]
fn web_and_native_find_items_beyond_the_loaded_main_table() {
    use boardcraft_client::{
        CellEdit, CellValue, Credentials, EditClient, EditError, NameEdit, TableWindow, TagsValue,
        encode_query,
    };
    use selection::{HIDDEN, SELECTED};
    use serde_json::json;
    use uuid::Uuid;

    let case = create::Case::new();
    let mut db = case.f.connect();
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-90','Earlier item',10+n FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &filler],
    )
    .unwrap();
    let literal = "Needle & +%_#?";
    let late = Uuid::from_u128(2001);
    for (id, title, position, state, parent) in [
        (late, literal, 1000_i64, 0, None),
        (Uuid::from_u128(2002), "Needle & +xx_#?", 1001, 0, None),
        (Uuid::from_u128(2003), literal, 1002, 1, None),
        (Uuid::from_u128(2004), literal, 1003, 0, Some(late)),
    ] {
        db.execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position,state,parent_item_id)
             VALUES($1,$2,'g-90',$3,$4,$5,$6)",
            &[&id, &SELECTED, &title, &position, &state, &parent],
        )
        .unwrap();
    }

    let column = Uuid::new_v4();
    let tagged = Uuid::from_u128(59);
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Tags','tags',2)",
        &[&column, &SELECTED],
    )
    .unwrap();
    let native = EditClient::sign_in(
        case.host.port,
        Credentials {
            new_password: None,
            identifier: "reader".into(),
            password: case.password.clone(),
        },
    )
    .unwrap();
    let tag = native
        .save_cell(
            SELECTED,
            column,
            tagged,
            &CellEdit {
                revision: 1,
                value: CellValue::Tags(Some(TagsValue::new(vec!["Turquoise".into()]))),
            },
        )
        .unwrap();
    let unfiltered = native.read_main_table_structure(SELECTED).unwrap();
    let first_page = native.read_main_table_window(SELECTED, 0, 48).unwrap();
    assert!(unfiltered.groups()[0].item_count() > 500);
    assert!(first_page.items.iter().all(|item| item.id != late));
    assert_eq!(unfiltered.search_revision(), None);
    assert_eq!(first_page.search_revision, None);

    let browser_path = |board, term| {
        format!(
            "/web/api/navigation/boards/{board}/main-table/window/0/48?search={}",
            encode_query(term),
        )
    };
    let literal_search = "  nEEDlE & +%_#?  ";
    create::rejected(
        case.request(
            None,
            "GET",
            &browser_path(SELECTED, literal_search),
            &json!(null),
        ),
        401,
    );
    create::rejected(
        case.request(
            Some(&case.pair),
            "GET",
            &browser_path(HIDDEN, literal_search),
            &json!(null),
        ),
        403,
    );
    assert!(matches!(
        native.read_main_table_structure_with_search(HIDDEN, literal_search),
        Err(EditError::PermissionDenied),
    ));
    for (query, counts, expected) in [
        (literal_search, [1, 0, 0], Some(late)),
        ("#tUrQuOiSe", [0, 0, 1], Some(tagged)),
        ("no title or tag matches", [0, 0, 0], None),
    ] {
        let structure = native
            .read_main_table_structure_with_search(SELECTED, query)
            .unwrap();
        assert!(structure.is_structure());
        assert_eq!(structure.revision(), unfiltered.revision());
        assert_eq!(
            structure
                .groups()
                .iter()
                .map(|group| (group.id(), group.item_count()))
                .collect::<Vec<_>>(),
            [
                ("g-90", counts[0]),
                ("g-10", counts[1]),
                ("g-20", counts[2])
            ],
        );
        let window = native
            .read_main_table_window_with_search(SELECTED, 0, 48, query)
            .unwrap();
        assert_eq!(window.board_revision, structure.revision());
        assert_eq!(window.view_revision, structure.view_revision());
        assert!(structure.search_revision().is_some());
        assert_eq!(window.search_revision, structure.search_revision());
        assert_eq!(
            window.items.iter().map(|item| item.id).collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
        let reply = case.request(
            Some(&case.pair),
            "GET",
            &browser_path(SELECTED, query),
            &json!(null),
        );
        assert_eq!(reply.status, 200);
        let browser = serde_json::from_str::<TableWindow>(&reply.body)
            .unwrap()
            .checked(0, 48)
            .unwrap();
        assert_eq!(browser.items, window.items);
        assert_eq!(browser.search_revision, window.search_revision);
        if expected == Some(tagged) {
            assert!(window.columns.cells.contains(&tag));
        }
    }
    let clear = native
        .read_main_table_structure_with_search(SELECTED, " ")
        .unwrap();
    assert_eq!(
        clear.groups()[0].item_count(),
        unfiltered.groups()[0].item_count()
    );
    assert_eq!(clear.revision(), unfiltered.revision());
    assert_eq!(clear.search_revision(), None);
    let cleared_page = native
        .read_main_table_window_with_search(SELECTED, 0, 48, "")
        .unwrap();
    assert_eq!(cleared_page.items, first_page.items);

    let before = native
        .read_main_table_structure_with_search(SELECTED, literal_search)
        .unwrap();
    native
        .rename(
            SELECTED,
            late,
            &NameEdit {
                title: "Former match".into(),
                revision: 1,
            },
        )
        .unwrap();
    native
        .rename(
            SELECTED,
            tagged,
            &NameEdit {
                title: literal.into(),
                revision: tag.revision,
            },
        )
        .unwrap();
    let changed = native
        .read_main_table_window_with_search(SELECTED, 0, 48, literal_search)
        .unwrap();
    assert_eq!(changed.board_revision, before.revision());
    assert_eq!(changed.view_revision, before.view_revision());
    assert_ne!(changed.search_revision, before.search_revision());
    assert_eq!(changed.items.len(), 1);
    assert_eq!(changed.items[0].id, tagged);
}

#[test]
fn web_and_native_filter_bounded_main_table_rows() {
    use boardcraft_client::{ColumnKind, MainTableGroup, TableWindow, ViewFilters, gql};
    use selection::{HIDDEN, SELECTED};
    use serde_json::json;
    use uuid::Uuid;

    let case = create::Case::new();
    let token =
        boardcraft_account::sign_in(&case.f.schema.config, "reader", &case.password).unwrap();
    let native = EditClient::with_bearer(case.host.port, token.encoded()).unwrap();
    let primary = native
        .read_column_structure(SELECTED)
        .unwrap()
        .columns
        .into_iter()
        .find(|column| column.kind == ColumnKind::Status)
        .unwrap()
        .id;
    let secondary = Uuid::new_v4();
    let matches: Vec<_> = (1000..1520).map(Uuid::from_u128).collect();
    let other_group = Uuid::from_u128(59);
    let archived = Uuid::from_u128(2001);
    let blank = Uuid::from_u128(2002);
    let absent = Uuid::from_u128(2003);
    let mut db = case.f.connect();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position)
         VALUES($1,$2,'Secondary status','status',20)",
        &[&secondary, &SELECTED],
    )
    .unwrap();
    db.execute(
        "DELETE FROM item_cells WHERE board_id=$1 AND column_id=$2",
        &[&SELECTED, &primary],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-90',CASE WHEN n IN (1,520) THEN 'Needle & +%_#?' ELSE 'Filler' END,10+n
         FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &matches],
    )
    .unwrap();
    for (index, item) in [archived, blank, absent].into_iter().enumerate() {
        db.execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position,state)
             VALUES($1,$2,'g-90','Needle & +%_#?',$3,$4)",
            &[
                &item,
                &SELECTED,
                &(1000 + index as i64),
                &i32::from(item == archived),
            ],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,value,revision)
         SELECT $1,$2,id,CASE WHEN n % 2 = 0 THEN 'done' ELSE 'stuck' END,1
         FROM unnest($3::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &primary, &matches],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,value,revision) VALUES
         ($1,$2,$3,'done',1),($1,$2,$4,'done',1),($1,$2,$5,NULL,1),($1,$6,$5,'done',1)",
        &[
            &SELECTED,
            &primary,
            &other_group,
            &archived,
            &blank,
            &secondary,
        ],
    )
    .unwrap();

    let filters = ViewFilters {
        status_values: vec!["done".into(), "stuck".into()],
        ..ViewFilters::default()
    };
    let snapshot = |db: &mut postgres::Client| -> String {
        db.query_one(
            "SELECT md5((SELECT jsonb_agg(i ORDER BY i.id)::text FROM board_items i WHERE board_id=$1)
             || (SELECT jsonb_agg(c ORDER BY c.item_id,c.column_id)::text FROM item_cells c WHERE board_id=$1)
             || (SELECT jsonb_agg(g ORDER BY g.id)::text FROM board_groups g WHERE board_id=$1)
             || (SELECT row_to_json(b)::text FROM boards b WHERE id=$1))",
            &[&SELECTED],
        )
        .unwrap()
        .get(0)
    };
    let unchanged = snapshot(&mut db);
    let before = native
        .read_main_table_structure_with_filters(SELECTED, "", &filters)
        .unwrap();
    assert!(before.is_structure());
    let counts = |table: &boardcraft_client::MainTableRead| {
        table
            .groups()
            .iter()
            .map(|g| g.item_count())
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(&before), [520, 0, 1]);
    assert!(before.search_revision().is_some());
    let first = native
        .read_main_table_window_with_filters(SELECTED, 0, 48, "", &filters)
        .unwrap();
    let ids = |window: &TableWindow| window.items.iter().map(|item| item.id).collect::<Vec<_>>();
    assert_eq!(ids(&first), matches[..48]);
    assert_eq!(first.search_revision, before.search_revision());
    let last = native
        .read_main_table_window_with_filters(SELECTED, 500, 48, "", &filters)
        .unwrap();
    assert_eq!(ids(&last), [&matches[500..], &[other_group]].concat());
    assert_eq!(last.search_revision, before.search_revision());

    let request = |pair, board, endpoint: &str, term, filters: &ViewFilters| {
        let call = gql::translate(
            "GET",
            &format!(
                "/navigation/boards/{board}/main-table/{endpoint}?{}",
                filters.main_table_query(term)
            ),
            None,
        )
        .unwrap();
        let reply = case.request(
            pair,
            "POST",
            "/web/api/graphql",
            &json!({"query":call.document,"variables":call.variables}),
        );
        (call, reply)
    };
    let (call, reply) = request(Some(&case.pair), SELECTED, "structure", "", &filters);
    assert_eq!(reply.status, 200);
    let (groups, meta): (Vec<MainTableGroup>, _) =
        gql::decode(&call, &serde_json::from_str(&reply.body).unwrap()).unwrap();
    assert_eq!(
        groups
            .iter()
            .map(|g| (g.id(), g.item_count()))
            .collect::<Vec<_>>(),
        [("g-90", 520), ("g-10", 0), ("g-20", 1)]
    );
    assert_eq!(meta.search_revision, before.search_revision());
    let (call, reply) = request(Some(&case.pair), SELECTED, "window/500/48", "", &filters);
    assert_eq!(reply.status, 200);
    let (browser, _): (TableWindow, _) =
        gql::decode(&call, &serde_json::from_str(&reply.body).unwrap()).unwrap();
    assert_eq!(ids(&browser), ids(&last));
    assert_eq!(browser.search_revision, before.search_revision());
    let (_, reply) = request(None, SELECTED, "structure", "", &filters);
    create::rejected(reply, 401);
    let (call, reply) = request(Some(&case.pair), HIDDEN, "window/0/48", "", &filters);
    assert_eq!(reply.status, 200);
    assert!(matches!(
        gql::decode::<TableWindow>(&call, &serde_json::from_str(&reply.body).unwrap()),
        Err(EditError::PermissionDenied),
    ));
    assert!(matches!(
        native.read_main_table_structure_with_filters(HIDDEN, "", &filters),
        Err(EditError::PermissionDenied),
    ));

    let search = " nEEDlE & +%_#? ";
    let group = ViewFilters {
        group_ids: vec!["g-90".into()],
        ..filters.clone()
    };
    let blank_status = ViewFilters {
        include_empty_status: true,
        status_values: vec![],
        ..group.clone()
    };
    let empty_group = ViewFilters {
        group_ids: vec!["g-10".into()],
        ..group.clone()
    };
    for (filter, expected) in [
        (group, vec![matches[0], matches[519]]),
        (blank_status, vec![blank, absent]),
        (empty_group, vec![]),
    ] {
        let table = native
            .read_main_table_structure_with_filters(SELECTED, search, &filter)
            .unwrap();
        let window = native
            .read_main_table_window_with_filters(SELECTED, 0, 48, search, &filter)
            .unwrap();
        assert_eq!(counts(&table), [expected.len(), 0, 0]);
        assert_eq!(ids(&window), expected);
        assert!(table.search_revision().is_some());
        assert_eq!(table.search_revision(), window.search_revision);
    }
    assert_eq!(snapshot(&mut db), unchanged);

    let removed = native
        .set_status(SELECTED, primary, matches[500], 1, None)
        .unwrap();
    assert_eq!(removed.value, None);
    native
        .set_status(SELECTED, primary, blank, 1, Some("stuck".into()))
        .unwrap();
    let after = native
        .read_main_table_structure_with_filters(SELECTED, "", &filters)
        .unwrap();
    let changed = native
        .read_main_table_window_with_filters(SELECTED, 500, 48, "", &filters)
        .unwrap();
    assert_eq!(after.revision(), before.revision());
    assert_eq!(after.view_revision(), before.view_revision());
    assert_eq!(counts(&after), counts(&before));
    assert_eq!(after.search_revision(), changed.search_revision);
    assert_ne!(before.search_revision(), changed.search_revision);
    assert_eq!(
        ids(&changed),
        [&matches[501..], &[blank, other_group]].concat()
    );
}

#[test]
fn web_and_native_read_only_the_edited_text_row_in_a_large_projection() {
    use boardcraft_client::{
        CellEdit, CellValue, ColumnKind, MainTableGroup, TableWindow, TypedCell, ViewFilters, gql,
    };
    use selection::{HIDDEN, SELECTED};
    use serde_json::{Value, json};
    use uuid::Uuid;

    let case = create::Case::new();
    let token =
        boardcraft_account::sign_in(&case.f.schema.config, "reader", &case.password).unwrap();
    let native = EditClient::with_bearer(case.host.port, token.encoded()).unwrap();
    let primary = native
        .read_column_structure(SELECTED)
        .unwrap()
        .columns
        .into_iter()
        .find(|column| column.kind == ColumnKind::Status)
        .unwrap()
        .id;
    let [notes, last_updated] = [Uuid::new_v4(), Uuid::new_v4()];
    let items: Vec<_> = (1000..1502).map(Uuid::from_u128).collect();
    let [item, sibling] = [items[500], items[501]];
    let mut db = case.f.connect();
    let destination = "exact-move-destination";
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active)
         VALUES($1,$2,'Moved',1000000,true)",
        &[&SELECTED, &destination],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES
         ($1,$3,'Notes','text',20),($2,$3,'Last updated','last_updated',21)",
        &[&notes, &last_updated, &SELECTED],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-90','Text review & paging',10+n
         FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &items],
    )
    .unwrap();
    db.execute(
        "INSERT INTO item_cells(board_id,column_id,item_id,value,revision)
         SELECT $1,$2,id,'done',1 FROM unnest($3::uuid[]) AS rows(id)",
        &[&SELECTED, &primary, &items],
    )
    .unwrap();
    let other_rows = |db: &mut postgres::Client| -> String {
        db.query_one(
            "SELECT md5(string_agg(to_jsonb(i)::text,'' ORDER BY i.id))
             FROM board_items i WHERE board_id=$1 AND id<>$2",
            &[&SELECTED, &item],
        )
        .unwrap()
        .get(0)
    };
    let unchanged = other_rows(&mut db);
    let filters = ViewFilters {
        status_values: vec!["done".into()],
        ..ViewFilters::default()
    };
    let search = "review & paging";
    let query = filters.main_table_query(search);
    let browser = |method, path: &str, input: Option<Value>| {
        let call = gql::translate(method, path, input.as_ref()).unwrap();
        let reply = case.request(
            Some(&case.pair),
            "POST",
            "/web/api/graphql",
            &json!({"query":call.document,"variables":call.variables}),
        );
        assert_eq!(reply.status, 200);
        let body: Value = serde_json::from_str(&reply.body).unwrap();
        (call, body)
    };
    let window = |offset| {
        native
            .read_main_table_window_with_filters(SELECTED, offset, 1, search, &filters)
            .unwrap()
    };
    let browser_window = |offset| {
        let (call, body) = browser(
            "GET",
            &format!("/navigation/boards/{SELECTED}/main-table/window/{offset}/1?{query}"),
            None,
        );
        gql::decode::<TableWindow>(&call, &body)
            .unwrap()
            .0
            .checked(offset, 1)
            .unwrap()
    };
    let item_path = |board, target| {
        format!("/navigation/boards/{board}/main-table/window/0/1?{query}&item={target}")
    };
    let projected_item = |target| {
        native
            .read_projected_table_item(SELECTED, target, search, &filters)
            .unwrap()
    };
    let projected_web_item = |target| {
        let (call, body) = browser("GET", &item_path(SELECTED, target), None);
        gql::decode::<TableWindow>(&call, &body)
            .unwrap()
            .0
            .checked_projected_item(target)
            .unwrap()
    };
    let initial = window(500);
    assert_eq!(initial.items[0].id, item);
    assert_eq!(initial.items[0].revision, 1);
    let original_sibling = window(501).items.remove(0);
    assert_eq!(original_sibling.id, sibling);
    let mut stamp = initial.search_revision;
    assert!(stamp.is_some());
    for exact in [projected_item(item), projected_web_item(item)] {
        assert_eq!(exact.offset, 500);
        assert_eq!(exact.items, initial.items);
        assert_eq!(exact.search_revision, stamp);
        assert_eq!(exact.columns.actor_id, case.member);
    }
    let (call, body) = browser("GET", &item_path(HIDDEN, item), None);
    assert!(matches!(
        gql::decode::<TableWindow>(&call, &body),
        Err(EditError::PermissionDenied)
    ));
    assert!(matches!(
        native.read_projected_table_item(HIDDEN, item, search, &filters),
        Err(EditError::PermissionDenied)
    ));
    let mut invalid_shape = gql::translate("GET", &item_path(SELECTED, item), None).unwrap();
    invalid_shape.variables["offset"] = json!(500);
    let invalid = case.request(
        Some(&case.pair),
        "POST",
        "/web/api/graphql",
        &json!({"query":invalid_shape.document,"variables":invalid_shape.variables}),
    );
    assert!(
        gql::decode::<TableWindow>(
            &invalid_shape,
            &serde_json::from_str(&invalid.body).unwrap()
        )
        .is_err()
    );

    let native_text = "  Native value & notes  ";
    let browser_text = "  Browser value %_ and notes  ";
    for (revision, before, text) in [(1, "", native_text), (2, native_text, browser_text)] {
        let edit = CellEdit {
            revision,
            value: CellValue::Text(Some(text.into())),
        };
        let saved = if revision == 1 {
            native.save_cell(SELECTED, notes, item, &edit).unwrap()
        } else {
            let save = |edit| {
                let (call, body) = browser(
                    "PUT",
                    &format!("/navigation/columns/{SELECTED}/{notes}/{item}"),
                    Some(serde_json::to_value(edit).unwrap()),
                );
                gql::decode::<TypedCell>(&call, &body).map(|(cell, _)| cell)
            };
            let history = native.item_activity(SELECTED, item).unwrap();
            db.batch_execute("ALTER TABLE item_activity ADD CONSTRAINT notes_retry CHECK (field <> 'Notes' OR revision <> 3)").unwrap();
            assert!(save(&edit).is_err());
            let retry_row = browser_window(500);
            for row in [&window(500), &retry_row] {
                assert_eq!(row.search_revision, stamp);
                assert_eq!((row.items[0].id, row.items[0].revision), (item, 2));
                assert!(row.columns.cells.iter().any(|cell| {
                    cell.item_id == item
                        && cell.column_id == notes
                        && cell.revision == 2
                        && cell.value == CellValue::Text(Some(native_text.into()))
                }));
            }
            assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
            db.batch_execute("ALTER TABLE item_activity DROP CONSTRAINT notes_retry")
                .unwrap();
            save(&CellEdit {
                revision: retry_row.items[0].revision,
                value: edit.value.clone(),
            })
            .unwrap()
        };
        assert_eq!(
            (saved.item_id, saved.column_id, saved.revision),
            (item, notes, revision + 1)
        );
        assert_eq!(saved.value, edit.value);

        let structure = native
            .read_main_table_structure_with_filters(SELECTED, search, &filters)
            .unwrap();
        assert_eq!(structure.groups()[0].item_count(), items.len());
        assert_eq!(
            (structure.revision(), structure.view_revision()),
            (initial.board_revision, initial.view_revision)
        );
        assert_ne!(structure.search_revision(), stamp);
        stamp = structure.search_revision();
        let (call, body) = browser(
            "GET",
            &format!("/navigation/boards/{SELECTED}/main-table/structure?{query}"),
            None,
        );
        let (_, meta) = gql::decode::<Vec<MainTableGroup>>(&call, &body).unwrap();
        assert_eq!(meta.search_revision, stamp);
        let changed = window(500);
        let browser_row = browser_window(500);
        let history = native.item_activity(SELECTED, item).unwrap();
        // The first edit also records the new cell's two default collections.
        assert_eq!(history.len(), revision as usize + 2);
        let entry = history.iter().find(|entry| entry.after == text).unwrap();
        let latest = &history[0];
        assert_eq!(
            (
                entry.field.as_str(),
                entry.before.as_str(),
                entry.after.as_str(),
                entry.revision,
                entry.actor_id
            ),
            ("Notes", before, text, saved.revision, case.member)
        );
        for row in [changed, browser_row] {
            assert_eq!(row.search_revision, stamp);
            assert_eq!(
                (row.items[0].id, row.items[0].revision),
                (item, saved.revision)
            );
            assert!(row.columns.cells.contains(&saved));
            assert!(row.columns.cells.iter().any(|cell| {
                cell.item_id == item
                    && cell.column_id == last_updated
                    && cell.revision == saved.revision
                    && matches!(&cell.value, CellValue::LastUpdated(updated)
                        if updated.at == latest.occurred_at && updated.actor_id == Some(case.member))
            }));
        }
        let neighbor = window(501);
        assert_eq!(neighbor.items, std::slice::from_ref(&original_sibling));
        assert_eq!(neighbor.search_revision, stamp);
    }
    assert_eq!(other_rows(&mut db), unchanged);
    let stored = db.query_one(
        "SELECT text_value,revision FROM item_cells WHERE board_id=$1 AND column_id=$2 AND item_id=$3",
        &[&SELECTED, &notes, &item],
    ).unwrap();
    assert_eq!(
        (stored.get::<_, String>(0).as_str(), stored.get::<_, i64>(1)),
        (browser_text, 3)
    );

    let recipe = Uuid::new_v4();
    let definition = json!({
        "trigger": {"kind":"column_changed","column_id":notes},
        "actions": [{"kind":"change_status","column_id":primary,"value":"working"}],
    })
    .to_string();
    db.execute(
        "INSERT INTO automations(id,board_id,name,trigger,action,enabled,created_by,definition)
         VALUES($1,$2,'Mark revised Notes as working','When Notes changes','Change Status',true,$3,$4::text::jsonb)",
        &[&recipe, &SELECTED, &case.member, &definition],
    )
    .unwrap();
    let before_history = native.item_activity(SELECTED, item).unwrap();
    let auto_text = "Notes after review";
    let saved = native
        .save_cell(
            SELECTED,
            notes,
            item,
            &CellEdit {
                revision: 3,
                value: CellValue::Text(Some(auto_text.into())),
            },
        )
        .unwrap();
    assert_eq!(saved.revision, 4);
    let structure = native
        .read_main_table_structure_with_filters(SELECTED, search, &filters)
        .unwrap();
    assert_ne!(structure.search_revision(), stamp);
    assert_eq!(structure.groups()[0].item_count(), items.len() - 1);
    for exact in [projected_item(item), projected_web_item(item)] {
        assert_eq!(
            (
                exact.board_revision,
                exact.view_revision,
                exact.search_revision
            ),
            (
                initial.board_revision,
                initial.view_revision,
                structure.search_revision()
            )
        );
        assert_eq!(exact.offset, 0);
        assert!(exact.items.is_empty());
        assert!(exact.columns.cells.is_empty());
        assert_eq!(exact.columns.actor_id, case.member);
    }
    assert_eq!(window(500).items, std::slice::from_ref(&original_sibling));
    assert_eq!(
        projected_web_item(sibling).items,
        std::slice::from_ref(&original_sibling)
    );
    let durable = native
        .read_projected_table_item(SELECTED, item, search, &ViewFilters::default())
        .unwrap();
    assert_eq!((durable.items[0].id, durable.items[0].revision), (item, 4));
    assert!(durable.columns.cells.contains(&saved));
    assert!(durable.columns.cells.iter().any(|cell| {
        cell.item_id == item
            && cell.column_id == primary
            && cell.revision == 4
            && cell.value == CellValue::Status(Some("working".into()))
    }));
    assert_eq!(other_rows(&mut db), unchanged);
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), before_history.len() + 2);
    assert!(history.iter().any(|entry| {
        entry.revision == 4
            && entry.field == "Notes"
            && entry.before == browser_text
            && entry.after == auto_text
    }));
    assert!(history.iter().any(|entry| {
        entry.revision == 4 && entry.before == "Done" && entry.after == "Working on it"
    }));

    db.execute(
        "UPDATE automations SET definition=$2::text::jsonb WHERE id=$1",
        &[
            &recipe,
            &json!({
                "trigger": {"kind":"column_changed","column_id":notes},
                "actions": [
                    {"kind":"change_status","column_id":primary,"value":"done"},
                    {"kind":"move_to_group","value":destination}
                ],
            })
            .to_string(),
        ],
    )
    .unwrap();
    let moved = native
        .save_cell(
            SELECTED,
            notes,
            item,
            &CellEdit {
                revision: 4,
                value: CellValue::Text(Some("Notes moved to the next group".into())),
            },
        )
        .unwrap();
    assert_eq!(moved.revision, 5);
    let moved_structure = native
        .read_main_table_structure_with_filters(SELECTED, search, &filters)
        .unwrap();
    assert_eq!(moved_structure.groups()[0].item_count(), 501);
    let destination_group = moved_structure.groups().last().unwrap();
    assert_eq!(destination_group.id(), destination);
    assert_eq!(destination_group.item_count(), 1);
    assert_ne!(moved_structure.search_revision(), stamp);
    assert_eq!(window(500).items, [original_sibling]);
    let new_position = window(501);
    assert_eq!(
        (new_position.items[0].id, new_position.items[0].revision),
        (item, 5)
    );
    for exact in [projected_item(item), projected_web_item(item)] {
        assert_eq!(exact.offset, 501);
        assert_eq!(exact.items, new_position.items);
        assert_eq!(exact.board_revision, initial.board_revision);
        assert_eq!(exact.view_revision, initial.view_revision);
        assert_eq!(exact.search_revision, moved_structure.search_revision());
        assert!(exact.columns.cells.contains(&moved));
    }
    assert_eq!(other_rows(&mut db), unchanged);
}

#[test]
fn web_and_native_select_a_group_beyond_the_loaded_main_table() {
    use boardcraft_client::{CellEdit, CellValue, GroupSelection, TagsValue, encode_query};
    use selection::{HIDDEN, SELECTED, selected_rows};
    use serde_json::json;
    use uuid::Uuid;

    let case = create::Case::new();
    let token =
        boardcraft_account::sign_in(&case.f.schema.config, "reader", &case.password).unwrap();
    let native = EditClient::with_bearer(case.host.port, token.encoded()).unwrap();
    let scoped = EditClient::with_bearer(case.f.host.port, token.encoded()).unwrap();
    let group = "g-90";
    let late = Uuid::from_u128(2001);
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    let mut db = case.f.connect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,$2,'Earlier item',10+n FROM unnest($3::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &group, &filler],
    )
    .unwrap();
    for (id, position, state, parent) in [
        (late, 1000_i64, 0_i32, None),
        (Uuid::from_u128(2002), 1001, 1, None),
        (Uuid::from_u128(2003), 1002, 0, Some(late)),
    ] {
        db.execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position,state,parent_item_id)
             VALUES($1,$2,$3,'Later item',$4,$5,$6)",
            &[&id, &SELECTED, &group, &position, &state, &parent],
        )
        .unwrap();
    }
    let column = Uuid::new_v4();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Tags','tags',2)",
        &[&column, &SELECTED],
    )
    .unwrap();
    let tagged = native
        .save_cell(
            SELECTED,
            column,
            late,
            &CellEdit {
                revision: 1,
                value: CellValue::Tags(Some(TagsValue::new(vec!["Turquoise".into()]))),
            },
        )
        .unwrap();

    let browser_path = |board, group, term| {
        format!(
            "/web/api/navigation/boards/{board}/main-table/group-selection?group={}&search={}",
            encode_query(group),
            encode_query(term),
        )
    };
    use create::rejected;
    rejected(
        case.request(
            None,
            "GET",
            &browser_path(SELECTED, group, ""),
            &json!(null),
        ),
        401,
    );
    rejected(
        case.request(
            Some(&case.pair),
            "GET",
            &browser_path(HIDDEN, group, ""),
            &json!(null),
        ),
        403,
    );
    assert!(matches!(
        scoped.read_group_selection(case.f.board, "main", ""),
        Err(EditError::Missing)
    ));
    assert!(matches!(
        native.read_group_selection(SELECTED, "g-30", ""),
        Err(EditError::Missing)
    ));

    let unfiltered = native.read_group_selection(SELECTED, group, "").unwrap();
    let expected: Vec<_> = selected_rows()
        .into_iter()
        .map(|item| item.id)
        .chain(filler)
        .chain([late])
        .collect();
    assert_eq!(
        unfiltered
            .items
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        expected
    );
    assert!(unfiltered.search_revision.is_none());
    assert_eq!(unfiltered.items.last().unwrap().revision, tagged.revision);
    assert!(
        native
            .read_group_selection(SELECTED, "g-10", "")
            .unwrap()
            .items
            .is_empty()
    );

    let search = "  #tUrQuOiSe  ";
    let structure = native
        .read_main_table_structure_with_search(SELECTED, search)
        .unwrap();
    let filtered = native
        .read_group_selection(SELECTED, group, search)
        .unwrap();
    assert_eq!(structure.revision(), filtered.board_revision);
    assert_eq!(structure.view_revision(), filtered.view_revision);
    assert!(filtered.search_revision.is_some());
    assert_eq!(structure.search_revision(), filtered.search_revision);
    assert_eq!(
        filtered.items,
        unfiltered.items[unfiltered.items.len() - 1..]
    );
    for (term, read) in [("", &unfiltered), (search, &filtered)] {
        let reply = case.request(
            Some(&case.pair),
            "GET",
            &browser_path(SELECTED, group, term),
            &json!(null),
        );
        assert_eq!(reply.status, 200);
        let wire: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(wire["items"][0].as_object().unwrap().len(), 3);
        assert!(wire.get("columns").is_none());
        let browser = serde_json::from_value::<GroupSelection>(wire)
            .unwrap()
            .checked(group, term)
            .unwrap();
        assert_eq!(browser.items, read.items);
        assert_eq!(browser.search_revision, read.search_revision);
    }

    let remaining = i32::try_from(GroupSelection::MAX_ITEMS - unfiltered.items.len()).unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT gen_random_uuid(),$1,$2,'Overflow item',2000+n FROM generate_series(1,$3::int) n",
        &[&SELECTED, &group, &remaining],
    )
    .unwrap();
    assert_eq!(
        native
            .read_group_selection(SELECTED, group, "")
            .unwrap()
            .items
            .len(),
        GroupSelection::MAX_ITEMS,
    );
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         VALUES(gen_random_uuid(),$1,$2,'Overflow item',2001+$3::int)",
        &[&SELECTED, &group, &remaining],
    )
    .unwrap();
    assert!(matches!(
        native.read_group_selection(SELECTED, group, ""),
        Err(EditError::InvalidDraft)
    ));
    assert_eq!(
        native
            .read_group_selection(SELECTED, group, search)
            .unwrap()
            .items,
        filtered.items
    );
}

#[test]
fn web_and_native_select_a_range_beyond_the_loaded_main_table() {
    use boardcraft_client::{RangeSelection, RangeSelectionGroup, encode_query};
    use selection::{HIDDEN, SELECTED};
    use serde_json::json;
    use uuid::Uuid;

    let case = create::Case::new();
    let token =
        boardcraft_account::sign_in(&case.f.schema.config, "reader", &case.password).unwrap();
    let native = EditClient::with_bearer(case.host.port, token.encoded()).unwrap();
    let anchor = Uuid::from_u128(73);
    let middle = Uuid::from_u128(61);
    let target = Uuid::from_u128(59);
    let intervening = Uuid::from_u128(2100);
    let outside_range = Uuid::from_u128(2101);
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    let mut db = case.f.connect();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         SELECT id,$1,'g-90','Earlier item',10+n FROM unnest($2::uuid[]) WITH ORDINALITY AS rows(id,n)",
        &[&SELECTED, &filler],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_items(id,board_id,group_id,title,position)
         VALUES($1,$3,'g-10','Reserve item',1000),($2,$3,'g-20','Ink outside range',1000)",
        &[&intervening, &outside_range, &SELECTED],
    )
    .unwrap();
    let first_child = Uuid::from_u128(2200);
    let last_child = Uuid::from_u128(2202);
    let other_child = Uuid::from_u128(2203);
    for (id, position, state, parent) in [
        (first_child, 2000_i64, 0_i32, Some(anchor)),
        (Uuid::from_u128(2201), 2001, 1, Some(anchor)),
        (last_child, 2002, 0, Some(anchor)),
        (other_child, 2003, 0, Some(middle)),
    ] {
        db.execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position,state,parent_item_id)
             VALUES($1,$2,'g-90','Child item',$3,$4,$5)",
            &[&id, &SELECTED, &position, &state, &parent],
        )
        .unwrap();
    }

    let expected: Vec<_> = [anchor, middle]
        .into_iter()
        .chain(filler.iter().copied())
        .chain([intervening, target])
        .collect();
    let forward = native
        .read_range_selection(SELECTED, anchor, target, "")
        .unwrap();
    assert_eq!(
        forward.items.iter().map(|item| item.id).collect::<Vec<_>>(),
        expected
    );
    assert!(forward.search_revision.is_none());
    let group = |group_id: &str, item_ids| RangeSelectionGroup {
        group_id: group_id.into(),
        item_ids,
    };
    let first_group = group("g-90", [anchor, middle].into_iter().chain(filler).collect());
    assert_eq!(
        forward.groups,
        [
            first_group.clone(),
            group("g-10", vec![intervening]),
            group("g-20", vec![target, outside_range]),
        ]
    );

    let browser_path = |board, first, last, search| {
        format!(
            "/web/api/navigation/boards/{board}/main-table/range-selection?anchor={first}&target={last}&search={}",
            encode_query(search),
        )
    };
    let browser_range = |first, last, search| {
        let reply = case.request(
            Some(&case.pair),
            "GET",
            &browser_path(SELECTED, first, last, search),
            &json!(null),
        );
        assert_eq!(reply.status, 200);
        serde_json::from_str::<RangeSelection>(&reply.body)
            .unwrap()
            .checked(first, last, search)
            .unwrap()
    };
    let reverse = browser_range(target, anchor, "");
    assert_eq!(reverse.items, forward.items);
    assert_eq!(reverse.groups, forward.groups);
    assert_eq!(reverse.board_revision, forward.board_revision);
    assert_eq!(reverse.view_revision, forward.view_revision);
    assert_eq!(reverse.search_revision, forward.search_revision);
    let same_endpoint = native
        .read_range_selection(SELECTED, anchor, anchor, "")
        .unwrap();
    assert_eq!(same_endpoint.items, forward.items[..1]);
    assert_eq!(same_endpoint.groups, [first_group]);

    let siblings = native
        .read_range_selection(SELECTED, last_child, first_child, "")
        .unwrap();
    assert_eq!(
        siblings
            .items
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [first_child, last_child]
    );
    assert!(siblings.groups.is_empty());
    for (first, last) in [(anchor, first_child), (first_child, other_child)] {
        assert!(matches!(
            native.read_range_selection(SELECTED, first, last, ""),
            Err(EditError::SelectionParent)
        ));
    }
    for last in [Uuid::from_u128(57), Uuid::from_u128(2201)] {
        assert!(matches!(
            native.read_range_selection(SELECTED, anchor, last, ""),
            Err(EditError::Missing)
        ));
    }

    let search = "  iNk  ";
    let filtered = browser_range(middle, target, search);
    assert_eq!(
        filtered.items,
        [
            forward.items[1].clone(),
            forward.items.last().unwrap().clone()
        ]
    );
    assert_eq!(
        filtered.groups,
        [
            group("g-90", vec![middle]),
            group("g-20", vec![target, outside_range])
        ]
    );
    let structure = native
        .read_main_table_structure_with_search(SELECTED, search)
        .unwrap();
    assert_eq!(filtered.search_revision, structure.search_revision());
    assert!(filtered.search_revision.is_some());
    assert!(matches!(
        native.read_range_selection(SELECTED, anchor, target, search),
        Err(EditError::Missing)
    ));
    create::rejected(
        case.request(
            Some(&case.pair),
            "GET",
            &browser_path(HIDDEN, anchor, target, ""),
            &json!(null),
        ),
        403,
    );
}

#[test]
fn web_reorder_requires_current_access_and_anchor() {
    reorder_checks::access();
}
#[test]
fn web_reorder_checks_revisions_and_replay() {
    reorder_checks::revision_and_replay();
    reorder_checks::migration();
}

#[test]
fn web_and_native_reorder_a_root_in_a_large_group() {
    reorder_checks::large_group();
}

#[test]
fn web_move_requires_current_group_access() {
    move_checks::access();
}

#[test]
fn web_move_checks_group_revision_and_order() {
    move_checks::revision_and_order();
    move_checks::migration();
}
mod fixture;
#[path = "fixture/navigation.rs"]
mod navigation;
#[path = "fixture/peer.rs"]
mod peer;
#[path = "fixture/selection.rs"]
mod selection;
#[path = "fixture/stored_session.rs"]
mod stored_session;

#[test]
fn web_create_requires_current_group_access() {
    create::access();
}

#[test]
fn web_create_is_atomic_and_replay_safe() {
    create::atomic();
}

#[test]
fn web_and_native_replay_an_item_at_the_end_of_a_large_group() {
    use boardcraft_client::{SavedItem, TableCommand, TableWindow};
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;

    let case = create::Case::new();
    let token =
        boardcraft_account::sign_in(&case.f.schema.config, "reader", &case.password).unwrap();
    let native = EditClient::with_bearer(case.host.port, token.encoded()).unwrap();
    let group = "g-90";
    let filler: Vec<_> = (1000..1501).map(Uuid::from_u128).collect();
    case.f
        .connect()
        .execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position)
             SELECT id,$1,$2,'Earlier item',10+n FROM unnest($3::uuid[]) WITH ORDINALITY AS rows(id,n)",
            &[&SELECTED, &group, &filler],
        )
        .unwrap();

    let baseline = native.read_main_table_structure(SELECTED).unwrap();
    assert_eq!(baseline.groups()[0].id(), group);
    let count = baseline.groups()[0].item_count();
    assert!(count > 500);
    let id = Uuid::new_v4();
    assert!(matches!(
        native.create_main_table_item(SELECTED, group, id, "   "),
        Err(EditError::InvalidDraft)
    ));
    let title = "  Added after the last item  ";
    let command = TableCommand::Create {
        id,
        group: group.into(),
        title: title.into(),
        parent: None,
    };
    let saved = native
        .create_main_table_item(SELECTED, group, id, title)
        .unwrap();
    assert_eq!(
        saved,
        SavedItem {
            parent_item_id: None,
            group_id: None,
            update_count: 0,
            id,
            title: title.trim().into(),
            revision: 1,
        }
    );

    let browser = |method, path: &str, body: &serde_json::Value| {
        let reply = case.request(Some(&case.pair), method, path, body);
        assert_eq!(reply.status, 200);
        serde_json::from_str::<serde_json::Value>(&reply.body).unwrap()
    };
    let replay = browser(
        command.method(),
        &format!("/web/api/navigation/boards/{SELECTED}{}", command.path()),
        &command.body(),
    );
    command.acknowledge(SELECTED, &replay).unwrap();
    assert_eq!(
        replay,
        json!({"id":id,"group_id":group,"title":saved.title,"revision":saved.revision})
    );

    let structure = native.read_main_table_structure(SELECTED).unwrap();
    assert_eq!(structure.groups()[0].item_count(), count + 1);
    let offset = count - 1;
    let window = native.read_main_table_window(SELECTED, offset, 2).unwrap();
    let browser_window = serde_json::from_value::<TableWindow>(browser(
        "GET",
        &format!("/web/api/navigation/boards/{SELECTED}/main-table/window/{offset}/2"),
        &json!(null),
    ))
    .unwrap()
    .checked(offset, 2)
    .unwrap();
    assert_eq!(window.items[0].id, *filler.last().unwrap());
    assert_eq!(window.items[1], saved);
    assert_eq!(browser_window.items, window.items);
    for window in [window, browser_window] {
        assert_eq!(window.board_revision, structure.revision());
        assert_eq!(window.view_revision, structure.view_revision());
    }
    assert_eq!(native.read_main_table_item(SELECTED, id).unwrap(), saved);
    let browser_row = serde_json::from_value::<SavedItem>(browser(
        "GET",
        &format!("/web/api/navigation/boards/{SELECTED}/items/{id}/name"),
        &json!(null),
    ))
    .unwrap();
    assert_eq!(browser_row, saved);
}

#[test]
fn web_browser_session_is_origin_bound() {
    browser_transport::check();
}

#[test]
fn web_groups_require_active_membership() {
    browser_transport::groups();
}

#[test]
fn group_migration_preserves_flat_boards() {
    use boardcraft_board::{Board, BoardId, ItemId, store};
    use uuid::Uuid;
    let schema = fixture::Schema::new();
    let connect = || schema.config.connect(postgres::NoTls).unwrap();
    let empty = selection::SIBLING;
    let full = selection::SELECTED;
    let mut db = connect();
    db.batch_execute(include_str!("../../board/migrations/0001_boards.sql"))
        .unwrap();
    db.batch_execute(include_str!(
        "../../board/migrations/0002_item_revision.sql"
    ))
    .unwrap();
    db.batch_execute("CREATE TABLE boardcraft_migrations(version integer PRIMARY KEY); INSERT INTO boardcraft_migrations VALUES (1),(2)").unwrap();
    db.execute("INSERT INTO boards VALUES ($1),($2)", &[&empty, &full])
        .unwrap();
    db.execute("INSERT INTO board_items(id,board_id,position,title,revision) VALUES ($1,$3,9,' Padded ',5),($2,$3,3,'Review',1)", &[&SECOND,&FIRST,&full]).unwrap();
    for _ in 0..2 {
        store::migrate(&mut db).unwrap();
        db = connect();
        let groups = db
            .query(
                "SELECT board_id,id,name,position,active FROM board_groups ORDER BY board_id",
                &[],
            )
            .unwrap();
        assert_eq!(groups.len(), 2);
        for (r, board) in groups.iter().zip([full, empty]) {
            assert_eq!(
                (
                    r.get::<_, Uuid>(0),
                    r.get::<_, &str>(1),
                    r.get::<_, &str>(2),
                    r.get::<_, i64>(3),
                    r.get::<_, bool>(4)
                ),
                (board, "main", "Items", 0, true)
            );
        }
        let items = db.query("SELECT board_id,group_id,id,position,title,revision FROM board_items ORDER BY position",&[]).unwrap();
        assert_eq!(items.len(), 2);
        for (r, (id, pos, title, rev)) in items
            .iter()
            .zip([(FIRST, 3, "Review", 1), (SECOND, 9, " Padded ", 5)])
        {
            assert_eq!(
                (
                    r.get::<_, Uuid>(0),
                    r.get::<_, &str>(1),
                    r.get::<_, Uuid>(2),
                    r.get::<_, i64>(3),
                    r.get::<_, &str>(4),
                    r.get::<_, i64>(5)
                ),
                (full, "main", id, pos, title, rev)
            );
        }
        assert!(
            store::load_items(&mut db, BoardId::new(empty).unwrap())
                .unwrap()
                .unwrap()
                .is_empty()
        );
    }
    let mut snapshot = Board::new(BoardId::new(Uuid::new_v4()).unwrap());
    snapshot
        .add_item(ItemId::new(Uuid::from_u128(91)).unwrap(), "New")
        .unwrap();
    store::create_board(&mut db, &snapshot).unwrap();
    let groups = store::load_groups(&mut connect(), snapshot.id())
        .ok()
        .unwrap();
    assert_eq!(groups.len(), 1);
    let g = &groups[0];
    assert_eq!(g.id, "main");
    assert_eq!(g.items.len(), 1);
    assert_eq!(
        (
            g.items[0].id.as_uuid().as_u128(),
            g.items[0].title.as_str(),
            g.items[0].revision
        ),
        (91, "New", 1)
    );
    db.execute("INSERT INTO board_groups SELECT $1,'empty-'||n,'Empty',0,true FROM generate_series(1,$2::bigint) n", &[&empty,&(store::GROUPED_ROW_LIMIT-1)]).unwrap();
    let err = db
        .execute(
            "UPDATE board_items SET group_id='empty-1' WHERE id=$1",
            &[&FIRST],
        )
        .unwrap_err();
    assert_eq!(
        err.code(),
        Some(&postgres::error::SqlState::FOREIGN_KEY_VIOLATION)
    );
    let empty = BoardId::new(empty).unwrap();
    assert_eq!(
        store::load_groups(&mut db, empty).ok().unwrap().len(),
        store::GROUPED_ROW_LIMIT as usize
    );
    db.execute(
        "INSERT INTO board_groups VALUES ($1,'overflow','Overflow',0,true)",
        &[&empty.as_uuid()],
    )
    .unwrap();
    assert!(matches!(
        store::load_groups(&mut db, empty),
        Err(store::GroupReadError::TooLarge)
    ));
}

use boardcraft_account::{Role, revoke};
use boardcraft_client::{Credentials, EditClient, EditError, NameEdit, SavedItem};
use caller::Caller;
use fixture::{FIRST, Fixture, SECOND};

fn rows(second: &str, revision: i64) -> [SavedItem; 2] {
    [(FIRST, "Review", 1), (SECOND, second, revision)].map(|(id, title, revision)| SavedItem {
        parent_item_id: None,
        group_id: Some("main".into()),
        update_count: 0,
        id,
        title: title.into(),
        revision,
    })
}

fn rename(client: &EditClient, f: &Fixture, revision: i64) -> Result<SavedItem, EditError> {
    client.rename(
        f.board,
        SECOND,
        &NameEdit {
            title: " Coral ".into(),
            revision,
        },
    )
}

#[test]
fn list_visible_boards_in_navigation_order() {
    let f = Fixture::start();
    let catalog = navigation::Catalog::seed(&f);
    let host = catalog.host(&f);
    let member = catalog.member.client(host.port);
    let viewer = catalog.viewer.client(host.port);
    assert_eq!(member.list_boards().unwrap(), catalog.open_for_member());
    assert_eq!(
        viewer.list_boards().unwrap(),
        [
            catalog.ash.clone(),
            catalog.amber.clone(),
            catalog.quartz.clone(),
            catalog.pine.clone()
        ]
    );
    assert_eq!(
        EditClient::new(host.port).list_boards(),
        Err(EditError::SessionRejected)
    );
    assert_eq!(
        catalog.member.client(f.host.port).list_boards(),
        Err(EditError::Missing)
    );
    catalog.check_state(&f, "member", false, true);
    catalog.check_limits(&f, &viewer);
}

#[test]
fn global_search_preserves_exact_destinations_across_pages_and_permissions() {
    use boardcraft_client::{GlobalSearchInput, SearchResultKind, SearchSort};
    use uuid::Uuid;

    let f = Fixture::start();
    let catalog = navigation::Catalog::seed(&f);
    let host = catalog.host(&f);
    let viewer = catalog.viewer.client(host.port);
    let member = catalog.member.client(host.port);
    let duplicate = Uuid::from_u128(720);
    let prefix = Uuid::from_u128(721);
    let mut db = f.connect();
    db.execute(
        "INSERT INTO board_groups(board_id,id,name,position,active)
         VALUES ($1,'search-work','Work',0,true)",
        &[&catalog.quartz.id],
    )
    .unwrap();
    for (id, title, created) in [
        (duplicate, "Review", "2026-11-01T00:00:00Z"),
        (prefix, "Review notes", "2026-11-02T00:00:00Z"),
    ] {
        db.execute(
            "INSERT INTO board_items(id,board_id,group_id,title,position,created_at)
             VALUES ($1,$2,'search-work',$3,0,$4::text::timestamptz)",
            &[&id, &catalog.quartz.id, &title, &created],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE board_items SET created_at='2026-10-31T00:00:00Z' WHERE board_id=$1",
        &[&catalog.ash.id],
    )
    .unwrap();

    let mut input = GlobalSearchInput {
        query: "review".into(),
        types: vec![SearchResultKind::Item],
        limit: 2,
        ..GlobalSearchInput::default()
    };
    let first = viewer.global_search(&input).unwrap();
    assert_eq!(first.total_count, 4);
    assert!(first.has_more);
    assert_eq!(first.results[0].item_id, Some(duplicate));
    assert_eq!(first.results[0].board_id, Some(catalog.quartz.id));
    assert_eq!(
        first.results[0].workspace_id,
        Some(catalog.quartz.workspace_id)
    );
    assert_eq!(first.results[0].group_name.as_deref(), Some("Work"));
    assert_eq!(first.results[1].board_id, Some(catalog.ash.id));
    assert_eq!(first.results[1].title, first.results[0].title);

    input.offset = first.results.len();
    let second = viewer.global_search(&input).unwrap();
    assert_eq!(second.total_count, 4);
    assert!(!second.has_more);
    assert_ne!(first.results[1].item_id, second.results[0].item_id);
    assert_eq!(second.results[0].board_id, Some(catalog.ash.id));
    assert_eq!(second.results[1].item_id, Some(prefix));
    assert_eq!(
        viewer
            .read(catalog.quartz.id)
            .unwrap()
            .into_iter()
            .find(|item| Some(item.id) == first.results[0].item_id)
            .unwrap()
            .title,
        "Review"
    );

    input.offset = 0;
    input.sort = SearchSort::Time;
    let latest = viewer.global_search(&input).unwrap();
    assert_eq!(latest.results[0].item_id, Some(prefix));

    let limited = member.global_search(&input).unwrap();
    assert_eq!(limited.total_count, 2);
    assert!(
        limited
            .results
            .iter()
            .all(|row| row.board_id == Some(catalog.quartz.id))
    );
    let member_home = member.search_home().unwrap();
    assert!(
        !member_home
            .workspaces
            .iter()
            .any(|row| row.id == catalog.ash.workspace_id.to_string())
    );
    assert!(
        !member_home
            .boards
            .iter()
            .any(|row| row.id == catalog.ash.id.to_string())
    );

    input.workspace_ids = vec![catalog.ash.workspace_id];
    assert_eq!(viewer.global_search(&input).unwrap().total_count, 2);
    let restricted = member.global_search(&input).unwrap();
    assert_eq!(restricted.total_count, 0);
    assert!(restricted.results.is_empty());
    assert!(restricted.board_tables.is_empty());
    assert!(!restricted.has_more);
    assert_eq!(
        EditClient::new(host.port).global_search(&input),
        Err(EditError::SessionRejected)
    );

    // The viewer can see Grove, but Birch is private with no grant.
    let private_board = viewer
        .global_search(&GlobalSearchInput {
            query: "Birch".into(),
            types: vec![SearchResultKind::Board],
            workspace_ids: vec![catalog.ash.workspace_id],
            ..GlobalSearchInput::default()
        })
        .unwrap();
    assert_eq!(private_board.total_count, 0);
    assert!(private_board.results.is_empty());
}

#[test]
fn global_search_checks_private_replies_files_and_archives_at_read_time() {
    use boardcraft_client::{
        GlobalSearchInput, SearchRelation, SearchResultKind as Kind, UpdateSearchFilter,
    };
    use uuid::Uuid;
    let f = Fixture::start();
    let catalog = navigation::Catalog::seed(&f);
    let host = catalog.host(&f);
    let viewer = catalog.viewer.client(host.port);
    let member = catalog.member.client(host.port);
    let mut db = f.connect();
    let board = catalog.ash.id;
    let item = fixture::FIRST;
    let author = catalog.viewer.id;
    let root = Uuid::new_v4();
    let reply = Uuid::new_v4();
    let file = Uuid::new_v4();
    db.execute("INSERT INTO item_updates(id,board_id,item_id,author_id,body,parent_id,mention_ids)
        VALUES($1,$2,$3,$4,'Review amber',NULL,'{}'),($5,$2,$3,$4,'Cobalt private reply https://example.test',$1,ARRAY[$4::uuid::text])",
        &[&root,&board,&item,&author,&reply]).unwrap();
    db.execute("INSERT INTO column_files(id,board_id,item_id,owner_id,name,size,content_type,content,post_id)
        VALUES($1,$2,$3,$4,'cobalt.pdf',1,'application/pdf',$5,$6)",&[&file,&board,&item,&author,&vec![1u8],&reply]).unwrap();
    let mut input = GlobalSearchInput {
        query: "cobalt".into(),
        relation: SearchRelation::MentionedMe,
        post_filters: vec![
            UpdateSearchFilter::IWrote,
            UpdateSearchFilter::HasAttachments,
            UpdateSearchFilter::HasLinks,
            UpdateSearchFilter::IsReply,
        ],
        ..Default::default()
    };
    let page = viewer.global_search(&input).unwrap();
    assert_eq!(page.total_count, 1);
    let post = &page.results[0];
    assert_eq!(
        (post.post_id, post.parent_post_id, post.item_id),
        (Some(reply), Some(root), Some(item))
    );
    assert_eq!(post.attachments[0].id, file);
    assert!(post.post_is_reply && post.attachments[0].available);
    input.relation = SearchRelation::Any;
    input.post_filters.clear();
    input.types = vec![Kind::Update, Kind::File];
    let page = viewer.global_search(&input).unwrap();
    assert_eq!(page.total_count, 2);
    assert!(
        page.results
            .iter()
            .any(|r| r.file_id == Some(file) && r.post_id == Some(reply))
    );
    assert_eq!(member.global_search(&input).unwrap().total_count, 0);
    assert!(member.search_suggestions("cobalt").unwrap().is_empty());
    // Keep the same session and search criteria across both permission changes.
    let grant: &[&(dyn postgres::types::ToSql + Sync)] =
        &[&catalog.ash.workspace_id, &catalog.member.id];
    db.execute("INSERT INTO workspace_members VALUES ($1,$2)", grant)
        .unwrap();
    assert_eq!(member.global_search(&input).unwrap().total_count, 2);
    db.execute(
        "DELETE FROM workspace_members WHERE workspace_id=$1 AND account_id=$2",
        grant,
    )
    .unwrap();
    let revoked = member.global_search(&input).unwrap();
    assert_eq!(revoked.total_count, 0);
    assert!(revoked.results.is_empty() && revoked.board_tables.is_empty());
    assert!(member.search_suggestions("cobalt").unwrap().is_empty());
    db.execute("UPDATE item_updates SET deleted=true WHERE id=$1", &[&root])
        .unwrap();
    assert_eq!(viewer.global_search(&input).unwrap().total_count, 0);
    db.execute(
        "UPDATE board_policies SET state='archived',active=false WHERE board_id=$1",
        &[&board],
    )
    .unwrap();
    input = GlobalSearchInput {
        relation: SearchRelation::ArchivedBoards,
        board_ids: vec![board],
        ..Default::default()
    };
    let archived = viewer.global_search(&input).unwrap();
    assert!(
        archived.results[0].archived
            && archived.results[0]
                .href
                .ends_with(&format!("archive?board={board}"))
    );
    assert_eq!(member.global_search(&input).unwrap().total_count, 0);
}

#[test]
fn global_search_history_keeps_personal_filters_with_their_reader() {
    use boardcraft_client::{GlobalSearchInput, SearchResultKind, SearchSort};
    use uuid::Uuid;

    let f = Fixture::start();
    let catalog = navigation::Catalog::seed(&f);
    let host = catalog.host(&f);
    let viewer = catalog.viewer.client(host.port);
    let member = catalog.member.client(host.port);
    let input = GlobalSearchInput {
        query: "Review".into(),
        types: vec![SearchResultKind::Item],
        workspace_ids: vec![catalog.ash.workspace_id],
        board_ids: vec![catalog.ash.id],
        group_ids: vec!["main".into()],
        sort: SearchSort::Time,
        date_from: Some("2026-11-01".into()),
        ..GlobalSearchInput::default()
    };
    let id = Uuid::new_v4();
    let saved = viewer
        .save_global_search(id, "November review", &input)
        .unwrap();
    viewer.remember_global_search(&input).unwrap();
    viewer.set_quick_search_for_toolbar(true).unwrap();

    let home = viewer.search_home().unwrap();
    assert_eq!(home.saved_searches, std::slice::from_ref(&saved));
    assert_eq!(home.saved_searches[0].input, input);
    assert_eq!(home.recent_searches[0].input, input);
    assert!(home.use_quick_search_for_toolbar);

    let other_home = member.search_home().unwrap();
    assert!(other_home.saved_searches.is_empty());
    assert!(other_home.recent_searches.is_empty());
    assert!(!other_home.use_quick_search_for_toolbar);
    let _ = member.delete_global_search(id);
    assert_eq!(viewer.search_home().unwrap().saved_searches, [saved]);

    viewer.clear_recent_searches().unwrap();
    let cleared = viewer.search_home().unwrap();
    assert!(cleared.recent_searches.is_empty());
    assert_eq!(cleared.saved_searches[0].id, id);
    viewer.delete_global_search(id).unwrap();
    assert!(viewer.search_home().unwrap().saved_searches.is_empty());
}

#[test]
fn superseded_json_routes_are_gone_and_graphql_keeps_web_binding() {
    use boardcraft_board::BoardId;
    use boardcraft_server::Host;
    use std::io::{Read, Write};

    fn request(port: u16, method: &str, path: &str, metadata: &str, body: &str) -> (u16, String) {
        let mut stream =
            std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n{metadata}\r\n",
            body.len()
        )
        .unwrap();
        write!(stream, "{body}").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, body.to_owned())
    }

    let f = Fixture::start();
    let s = selection::Selection::new(&f);
    let web = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let target = format!("/boards/{}", f.board);
    let other = format!("/boards/{}", selection::SELECTED);
    let mode = "Sec-Fetch-Mode: navigate\r\n";
    let dest = "Sec-Fetch-Dest: document\r\n";
    let doc = format!("{mode}{dest}");
    // Product reads and writes are GraphQL operations; the old JSON operation
    // routes are not reachable on any host.
    for port in [web.port, s.host.port, f.host.port] {
        for path in [&target, &other] {
            let (status, body) = request(port, "GET", path, &doc, "");
            assert_eq!(status, 404);
            assert!(body.is_empty());
        }
    }
    for path in [
        format!("{other}/"),
        format!("{other}?view=main"),
        other.replace('-', ""),
        format!("/boards/{}", uuid::Uuid::nil()),
        format!("/boards/{:X}", selection::SELECTED.hyphenated()),
    ] {
        let (status, body) = request(web.port, "GET", &path, &doc, "");
        assert!(status >= 400 && body.is_empty());
    }
    // The browser endpoint requires the origin-bound session pair; a bearer-only
    // caller is the native transport and keeps working on the same host.
    let client = EditClient::with_bearer(web.port, s.token.encoded()).unwrap();
    client.read(f.board).unwrap();
    let query = r#"{"query":"{ apiVersion }"}"#;
    assert_eq!(
        request(
            web.port,
            "POST",
            "/web/api/graphql",
            &format!("Origin: http://127.0.0.1:{}\r\n", web.port),
            query
        )
        .0,
        401
    );
    assert_eq!(
        request(
            web.port,
            "POST",
            "/web/api/graphql",
            "Origin: http://wrong\r\nBoardcraft-Web: binding\r\n",
            query
        )
        .0,
        403
    );
    s.check(&f, true);
}

#[test]
fn web_selected_rename_requires_current_access() {
    use selection::{SELECTED, Selection};
    let f = Fixture::start();
    let s = Selection::new(&f);
    let item = uuid::Uuid::from_u128(61);
    let nav = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let scoped = EditClient::with_bearer(f.host.port, s.token.encoded()).unwrap();
    let edit = NameEdit {
        title: "Coral".into(),
        revision: 1,
    };
    // The scoped host only exposes its own board.
    assert_eq!(
        scoped.rename(SELECTED, item, &edit),
        Err(EditError::Missing)
    );
    // An item from another board is not addressable through this grant.
    assert_eq!(
        nav.rename(SELECTED, uuid::Uuid::from_u128(62), &edit),
        Err(EditError::Missing)
    );
    s.membership(&f, false);
    assert_eq!(
        nav.rename(SELECTED, item, &edit),
        Err(EditError::PermissionDenied)
    );
    s.check(&f, false);
    s.membership(&f, true);
    s.session.revoke(&f);
    assert_eq!(
        nav.rename(SELECTED, item, &edit),
        Err(EditError::SessionRejected)
    );
}

#[test]
fn selected_board_read_checks_current_membership() {
    use selection::*;
    let f = Fixture::start();
    let s = Selection::new(&f);
    let client = EditClient::with_bearer(s.host.port, s.token.encoded()).unwrap();
    let ordinary = EditClient::with_bearer(f.host.port, s.token.encoded()).unwrap();
    // The scoped developer host exposes only its own board; the navigation host
    // reads any visible board through the same `board` operation.
    assert_eq!(
        ordinary.read_selected_board(SELECTED),
        Err(EditError::Missing)
    );
    assert_eq!(ordinary.read(SELECTED), Err(EditError::Missing));
    assert_eq!(
        ordinary.rename(
            SELECTED,
            selected_rows()[0].id,
            &NameEdit {
                title: "New".into(),
                revision: 1
            }
        ),
        Err(EditError::Missing)
    );
    assert_eq!(client.read(SELECTED).unwrap(), selected_rows());
    assert_eq!(
        client.read_selected_board(SELECTED).unwrap(),
        selected_rows()
    );
    assert_eq!(
        client.read_selected_board(HIDDEN),
        Err(EditError::PermissionDenied)
    );
    // The host's own board is readable even when it sits outside the selected
    // catalog; the unified operation reports the same rows to every client.
    assert_eq!(
        client.read_selected_board(f.board).unwrap(),
        rows("Review", 1)
    );
    s.check(&f, true);
    s.membership(&f, false);
    assert_eq!(
        client.read_selected_board(SELECTED),
        Err(EditError::PermissionDenied)
    );
    // The superseded JSON read is gone; GraphQL reports the denial as a field
    // error, so the client's typed error mapping is the shared contract.
    client.resolve().unwrap();
    s.check(&f, false);
    s.session.revoke(&f);
    assert_eq!(
        client.read_selected_board(SELECTED),
        Err(EditError::SessionRejected)
    );
}

#[test]
fn workspace_membership_changes_refresh_list_and_access() {
    let f = Fixture::start();
    let catalog = navigation::Catalog::seed(&f);
    let host = catalog.host(&f);
    let client = catalog.member.client(host.port);
    let original = rows("Review", 1);
    assert_eq!(client.list_boards().unwrap(), catalog.open_for_member());
    denied(&client, &f, EditError::PermissionDenied, &original);
    catalog.check_state(&f, "member", false, true);

    let membership: &[&(dyn postgres::types::ToSql + Sync)] =
        &[&catalog.ash.workspace_id, &catalog.member.id];
    f.connect()
        .execute("INSERT INTO workspace_members VALUES ($1,$2)", membership)
        .unwrap();
    let joined = catalog.joined_for_member();
    assert_eq!(client.list_boards().unwrap(), joined);
    let read = client.read_with_access(f.board).unwrap();
    assert!(read.can_edit);
    assert_eq!(read.rows, original);
    // The unified board read follows authorization, not a scoped route: the
    // amber board is now visible and reads empty.
    assert_eq!(client.read(catalog.amber.id).unwrap(), Vec::new());
    assert_eq!(
        client.rename(
            catalog.amber.id,
            SECOND,
            &NameEdit {
                title: "Coral".into(),
                revision: 1
            }
        ),
        Err(EditError::Missing)
    );
    catalog.check_state(&f, "member", true, true);

    f.connect()
        .execute(
            "UPDATE accounts SET role='viewer' WHERE id=$1",
            &[&catalog.member.id],
        )
        .unwrap();
    assert_eq!(client.list_boards().unwrap(), joined);
    let read = client.read_with_access(f.board).unwrap();
    assert!(!read.can_edit);
    assert_eq!(read.rows, original);
    assert_eq!(rename(&client, &f, 1), Err(EditError::PermissionDenied));
    catalog.check_state(&f, "viewer", true, true);

    f.connect()
        .execute(
            "DELETE FROM workspace_members WHERE workspace_id=$1 AND account_id=$2",
            membership,
        )
        .unwrap();
    assert_eq!(client.list_boards().unwrap(), catalog.open_for_member());
    denied(&client, &f, EditError::PermissionDenied, &original);
    catalog.check_state(&f, "viewer", false, true);

    f.connect()
        .batch_execute("ALTER TABLE board_subscribers RENAME TO unavailable_subscribers")
        .unwrap();
    assert_eq!(client.list_boards(), Err(EditError::AccessUnavailable));
    f.connect()
        .batch_execute("ALTER TABLE unavailable_subscribers RENAME TO board_subscribers")
        .unwrap();
    assert_eq!(client.list_boards().unwrap(), catalog.open_for_member());

    f.connect()
        .execute(
            "UPDATE workspaces SET is_open=false WHERE id=$1",
            &[&catalog.amber.workspace_id],
        )
        .unwrap();
    assert!(client.list_boards().unwrap().is_empty());
    client.resolve().unwrap();
    catalog.check_state(&f, "viewer", false, true);
    revoke(&f.schema.config, &catalog.member.token).unwrap();
    assert_eq!(client.list_boards(), Err(EditError::SessionRejected));
    catalog.check_state(&f, "viewer", false, false);
}

fn denied(client: &EditClient, f: &Fixture, error: EditError, expected: &[SavedItem]) {
    assert_eq!(client.read(f.board).unwrap_err(), error);
    assert_eq!(
        client
            .rename(
                f.board,
                SECOND,
                &NameEdit {
                    title: "Must not persist".into(),
                    revision: expected[1].revision
                }
            )
            .unwrap_err(),
        error
    );
    f.check_store(expected);
}

#[test]
fn stored_bearer_reopens_only_while_authorized() {
    use stored_session::{StoredSession, assert_no_session};
    let password = uuid::Uuid::new_v4().simple().to_string();
    // Upgrade a populated packet 14 schema. Its subscriber still has direct
    // private access, even though there was no workspace ID or catalog name.
    let f = Fixture::before_host(["Review", "Review"], |config, db, board| {
        boardcraft_account::migrate(config).unwrap();
        db.batch_execute(include_str!("../migrations/0001_private_board_access.sql"))
            .unwrap();
        let owner = fixture::seed_account_on(
            db,
            "creator",
            &uuid::Uuid::new_v4().to_string(),
            Role::Member,
        );
        let member = fixture::seed_account_on(db, "boardmember", &password, Role::Member);
        db.execute(
            "INSERT INTO open_workspace_private_boards VALUES ($1,$2)",
            &[&board, &owner],
        )
        .unwrap();
        db.execute(
            "INSERT INTO private_board_subscribers VALUES ($1,$2)",
            &[&board, &member],
        )
        .unwrap();
    });
    let member = f
        .connect()
        .query_one("SELECT id FROM accounts WHERE username='boardmember'", &[])
        .unwrap()
        .get(0);
    let credentials = || Credentials {
        new_password: None,
        identifier: "boardmember".into(),
        password: password.clone(),
    };
    let port = f.host.port;
    assert!(matches!(
        EditClient::sign_in_with_storage(port, credentials(), |_| Err(EditError::HostFault)),
        Err(EditError::HostFault)
    ));
    assert_no_session(&f);
    let mut stored = String::new();
    let client = EditClient::sign_in_with_storage(port, credentials(), |s| {
        stored = s.to_owned();
        Ok::<_, EditError>(())
    })
    .unwrap();
    let discovery = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    assert!(
        EditClient::with_bearer(discovery.port, &stored)
            .unwrap()
            .list_boards()
            .unwrap()
            .is_empty()
    );
    rename(&client, &f, 1).unwrap();
    drop(client);
    let original = StoredSession::only(&f, member);
    let reopened = EditClient::with_bearer(port, &stored).unwrap();
    reopened.resolve().unwrap();
    let saved = rows("Coral", 2);
    assert_eq!(reopened.read(f.board).unwrap(), saved);
    f.check_store(&saved);
    f.connect()
        .execute("DELETE FROM board_policies WHERE board_id=$1", &[&f.board])
        .unwrap();
    reopened.resolve().unwrap();
    denied(&reopened, &f, EditError::PermissionDenied, &saved);
    assert!(StoredSession::only(&f, member) == original);
    original.revoke(&f);
    assert_eq!(reopened.resolve(), Err(EditError::SessionRejected));
    f.check_store(&saved);
}

#[test]
fn explicit_logout_isolates_sessions() {
    let f = Fixture::start();
    let password = uuid::Uuid::new_v4().simple().to_string();
    let member = f.seed_account("boardmember", &password, Role::Member);
    f.set_creator(member);
    let credentials = || Credentials {
        new_password: None,
        identifier: "boardmember".into(),
        password: password.clone(),
    };
    let a = EditClient::sign_in(f.host.port, credentials()).unwrap();
    let b = peer::Peer::sign_in(&f, member, credentials());
    let original = rows("Review", 1);
    assert_eq!(a.read(f.board).unwrap(), original);
    assert_eq!(b.client.read(f.board).unwrap(), original);
    assert_eq!(
        EditClient::new(f.host.port).logout(),
        Err(EditError::SessionRejected)
    );
    b.check(&f, true);

    a.logout().unwrap();
    b.check(&f, false);
    f.check_store(&original);
    assert_eq!(a.resolve(), Err(EditError::SessionRejected));
    denied(&a, &f, EditError::SessionRejected, &original);
    a.logout().unwrap(); // A lost acknowledgment can be retried explicitly.
    b.check(&f, false);
    b.client.resolve().unwrap();
    assert_eq!(b.client.read(f.board).unwrap(), original);
}

#[test]
fn connected_member_sign_in_reject_then_correct() {
    let f = Fixture::with_titles(["Review sketch", "Ink"]);
    let password = uuid::Uuid::new_v4().simple().to_string();
    let id = f.seed_account("boardmember", &password, Role::Member);
    f.set_creator(id);
    let login = |password: String| {
        EditClient::sign_in(
            f.host.port,
            Credentials {
                new_password: None,
                identifier: "boardmember".into(),
                password,
            },
        )
    };
    let sessions = || {
        f.connect()
            .query("SELECT account_id FROM account_sessions", &[])
            .unwrap()
            .into_iter()
            .map(|r| r.get::<_, uuid::Uuid>(0))
            .collect::<Vec<_>>()
    };
    let mut original = rows("Ink", 1);
    original[0].title = "Review sketch".into();
    assert!(matches!(
        login(format!("{password}x")),
        Err(EditError::SessionRejected)
    ));
    assert!(sessions().is_empty());
    f.check_store(&original);
    let client = login(password).unwrap();
    client.resolve().unwrap();
    assert_eq!(sessions(), [id]);
    assert_eq!(client.read(f.board).unwrap(), original);
    f.check_store(&original);
    let mut saved = original;
    saved[1].title = "Coral".into();
    saved[1].revision = 2;
    assert_eq!(rename(&client, &f, 1).unwrap(), saved[1]);
    f.check_store(&saved);
    f.connect()
        .execute("DELETE FROM account_sessions WHERE account_id=$1", &[&id])
        .unwrap();
    assert_eq!(client.resolve(), Err(EditError::SessionRejected));
    denied(&client, &f, EditError::SessionRejected, &saved);
}

#[test]
fn viewer_reads_but_cannot_rename() {
    let f = Fixture::start();
    let _creator = Caller::board_creator(&f);
    let viewer = Caller::sign_in(&f, Role::Viewer);
    f.connect()
        .execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES ($1,$2)",
            &[&f.board, &viewer.id],
        )
        .unwrap();
    let client = viewer.client(f.host.port);
    let original = rows("Review", 1);
    let read = client.read_with_access(f.board).unwrap();
    assert!(!read.can_edit);
    assert_eq!(read.rows, original);
    assert_eq!(rename(&client, &f, 1), Err(EditError::PermissionDenied));
    f.check_store(&original);
    revoke(&f.schema.config, &viewer.token).unwrap();
    denied(&client, &f, EditError::SessionRejected, &original);
    denied(
        &EditClient::new(f.host.port),
        &f,
        EditError::SessionRejected,
        &original,
    );
}

#[test]
fn member_edits_within_scope() {
    let f = Fixture::start();
    let member = Caller::board_creator(&f);
    let original = rows("Review", 1);
    let committed = rows("Coral", 2);
    let client = member.client(f.host.port);
    let read = client.read_with_access(f.board).unwrap();
    assert!(read.can_edit);
    assert_eq!(read.rows, original);
    assert_eq!(
        rename(&client, &f, original[1].revision).unwrap(),
        committed[1]
    );
    assert_eq!(member.client(f.host.port).read(f.board).unwrap(), committed);
    f.check_store(&committed);
    let outsider = Caller::sign_in(&f, Role::Member);
    // A real subscription on a different board is not transferable.
    let other_board = uuid::Uuid::new_v4();
    let mut db = f.connect();
    db.execute("INSERT INTO boards(id) VALUES ($1)", &[&other_board])
        .unwrap();
    db.execute(
        "INSERT INTO board_policies(board_id,creator_id) VALUES ($1,$2)",
        &[&other_board, &member.id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_subscribers(board_id,account_id) VALUES ($1,$2)",
        &[&other_board, &outsider.id],
    )
    .unwrap();
    denied(
        &outsider.client(f.host.port),
        &f,
        EditError::PermissionDenied,
        &committed,
    );
    f.connect()
        .batch_execute("ALTER TABLE account_sessions RENAME TO unavailable_sessions")
        .unwrap();
    denied(&client, &f, EditError::AccessUnavailable, &committed);
    f.connect()
        .batch_execute("ALTER TABLE unavailable_sessions RENAME TO account_sessions")
        .unwrap();
    f.connect()
        .execute(
            "UPDATE accounts SET role='viewer' WHERE id=$1",
            &[&member.id],
        )
        .unwrap();
    let read = client.read_with_access(f.board).unwrap();
    assert!(!read.can_edit);
    assert_eq!(read.rows, committed);
    assert_eq!(
        client.rename(
            f.board,
            SECOND,
            &NameEdit {
                title: "Another name".into(),
                revision: 2
            }
        ),
        Err(EditError::PermissionDenied)
    );
    f.check_store(&committed);
    f.connect()
        .execute("DELETE FROM board_policies WHERE board_id=$1", &[&f.board])
        .unwrap();
    denied(&client, &f, EditError::PermissionDenied, &committed);
}

#[test]
fn typed_text_and_automation_routes_save_list_toggle_archive_and_record_runs() {
    use boardcraft_account::Role;
    use boardcraft_board::BoardId;
    use boardcraft_client::{
        AutomationAction, AutomationActionKind, AutomationDefinition, AutomationRecipient,
        AutomationTrigger, AutomationTriggerKind, EditClient, NameEdit, SaveAutomationRule,
    };
    let f = fixture::Fixture::start();
    let owner = f.seed_account("automation-owner", "automation-password", Role::Owner);
    let workspace = uuid::Uuid::new_v4();
    {
        let mut db = f.connect();
        db.execute(
            "INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES($1,$2,'Automation',0,true,false)",
            &[&workspace, &owner],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) VALUES($1,$2,'Review',0,'private',$3,true)",
            &[&f.board, &workspace, &owner],
        )
        .unwrap();
        db.execute(
            "INSERT INTO workspace_members VALUES($1,$2)",
            &[&workspace, &owner],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_subscribers VALUES($1,$2)",
            &[&f.board, &owner],
        )
        .unwrap();
    }
    let host = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let token =
        boardcraft_account::sign_in(&f.schema.config, "automation-owner", "automation-password")
            .unwrap();
    let c = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let catalog = c.automation_catalog(f.board).unwrap();
    assert!(
        catalog
            .columns
            .iter()
            .any(|column| column.id == "Name" && column.kind == "text")
    );
    assert_eq!(catalog.maximum_rules, 250);
    let input = SaveAutomationRule {
        id: format!("custom-{}", uuid::Uuid::new_v4().simple()),
        expected_revision: 0,
        name: "Renamed items".into(),
        enabled: true,
        definition: AutomationDefinition {
            trigger: AutomationTrigger {
                kind: AutomationTriggerKind::ColumnChanged,
                column_id: Some("Name".into()),
                value: None,
                previous_value: None,
            },
            conditions: Vec::new(),
            actions: vec![AutomationAction {
                kind: AutomationActionKind::Notify,
                column_id: None,
                value: None,
                person_ids: Vec::new(),
                days: 0,
                recipient: Some(AutomationRecipient::Creator),
                title: Some("Renamed".into()),
                message: Some("{item.name} was renamed".into()),
                date_basis: None,
            }],
            conditions_mode: Default::default(),
            action_groups: Vec::new(),
        },
    };
    let saved = c.save_automation_rule(f.board, &input).unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.trigger, "When Name changes");
    assert_eq!(c.list_automation_rules(f.board, false, 0).unwrap().len(), 1);
    assert_eq!(c.list_automation_rules(f.board, true, 0).unwrap().len(), 0);

    let renamed = c
        .rename_main_table_item(
            f.board,
            fixture::FIRST,
            &NameEdit {
                title: "Review renamed".into(),
                revision: 1,
            },
        )
        .unwrap();
    assert_eq!(renamed.title, "Review renamed");
    let history = c.automation_history(f.board, None, 0).unwrap();
    assert_eq!(history.runs.len(), 1);
    assert_eq!(
        history.runs[0].outcome,
        boardcraft_client::AutomationOutcome::Succeeded
    );
    boardcraft_server::notification_delivery::deliver_due(&mut f.connect()).unwrap();
    let inbox = c.list_notifications(false).unwrap();
    assert_eq!(inbox.unread, 1);
    assert!(inbox.notifications[0].message.contains("Review renamed"));

    let status = c.read_status(f.board).unwrap();
    let column = status.column_id;
    let mut status_rule = input.clone();
    status_rule.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    status_rule.name = "Finish working items".into();
    status_rule.definition.trigger.column_id = Some(column.to_string());
    status_rule.definition.trigger.value = Some("working".into());
    status_rule.definition.actions.insert(
        0,
        AutomationAction {
            kind: AutomationActionKind::ChangeStatus,
            column_id: Some(column.to_string()),
            value: Some("done".into()),
            person_ids: Vec::new(),
            days: 0,
            recipient: None,
            title: None,
            message: None,
            date_basis: None,
        },
    );
    c.save_automation_rule(f.board, &status_rule).unwrap();
    let finished = c
        .set_status(f.board, column, fixture::FIRST, 2, Some("working".into()))
        .unwrap();
    assert_eq!(
        (finished.value.as_deref(), finished.revision),
        (Some("done"), 3)
    );
    assert_eq!(
        c.read_main_table_item(f.board, fixture::FIRST)
            .unwrap()
            .revision,
        3
    );
    let entries = c.item_activity(f.board, fixture::FIRST).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries
            .iter()
            .take(2)
            .map(|e| (&*e.field, &*e.before, &*e.after, e.revision))
            .collect::<Vec<_>>(),
        [
            ("Status", "", "Done", 3),
            ("name", "Review", "Review renamed", 2),
        ]
    );
    let runs = c.automation_history(f.board, None, 0).unwrap();
    boardcraft_server::notification_delivery::deliver_due(&mut f.connect()).unwrap();
    let notifications = c.list_notifications(false).unwrap();
    assert_eq!(runs.runs.len(), 2);
    assert_eq!(notifications.unread, 2);
    // An automatic-effect failure rejects the whole Status write, including
    // its history, shared item revision, run and notification.
    f.connect()
        .batch_execute("ALTER TABLE automation_runs ADD CONSTRAINT status_automation_failure CHECK (item_revision <= 3)")
        .unwrap();
    assert!(
        c.set_status(f.board, column, fixture::FIRST, 1, Some("working".into()))
            .is_err()
    );
    assert_eq!(
        c.read_status(f.board)
            .unwrap()
            .cells
            .iter()
            .find(|cell| cell.item_id == fixture::FIRST),
        Some(&finished)
    );
    assert_eq!(c.item_activity(f.board, fixture::FIRST).unwrap(), entries);
    assert_eq!(c.automation_history(f.board, None, 0).unwrap(), runs);
    assert_eq!(c.list_notifications(false).unwrap(), notifications);
    // A deferred COMMIT failure also leaves no accepted value or history.
    f.connect()
        .batch_execute(
            "ALTER TABLE item_cells ADD CONSTRAINT status_commit_failure UNIQUE (column_id,value) DEFERRABLE INITIALLY DEFERRED",
        )
        .unwrap();
    assert!(
        c.set_status(f.board, column, fixture::SECOND, 1, Some("done".into()))
            .is_err()
    );
    let untouched = c
        .read_status(f.board)
        .unwrap()
        .cells
        .into_iter()
        .find(|cell| cell.item_id == fixture::SECOND)
        .unwrap();
    assert_eq!((untouched.value, untouched.revision), (None, 1));
    assert!(
        c.item_activity(f.board, fixture::SECOND)
            .unwrap()
            .is_empty()
    );

    f.connect()
        .batch_execute("ALTER TABLE item_cells DROP CONSTRAINT status_commit_failure; ALTER TABLE automation_runs DROP CONSTRAINT status_automation_failure")
        .unwrap();
    let net_unchanged = c
        .set_status(f.board, column, fixture::FIRST, 1, Some("working".into()))
        .unwrap();
    assert_eq!(
        (net_unchanged.value.as_deref(), net_unchanged.revision),
        (Some("done"), 4)
    );
    assert_eq!(c.item_activity(f.board, fixture::FIRST).unwrap(), entries);
    // Create, move and rename acknowledgements carry the final shared item
    // revision after their automatic Status effects have completed.
    let mut created_rule = status_rule.clone();
    created_rule.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    created_rule.name = "New items start done".into();
    created_rule.definition.trigger.kind = AutomationTriggerKind::ItemCreated;
    created_rule.definition.trigger.column_id = None;
    created_rule.definition.trigger.value = None;
    created_rule.definition.actions.truncate(1);
    let mut automated_move = created_rule.definition.actions[0].clone();
    automated_move.kind = AutomationActionKind::MoveToGroup;
    automated_move.column_id = Some("Group".into());
    automated_move.value = Some("reserve".into());
    created_rule.definition.actions.push(automated_move);
    f.connect().execute("INSERT INTO board_groups(board_id,id,name,position,active) VALUES($1,'reserve','Reserve',1,true)", &[&f.board]).unwrap();
    c.save_automation_rule(f.board, &created_rule).unwrap();
    let group_stamp = |item: uuid::Uuid| {
        let row = f.connect().query_one(
            "SELECT i.group_revision,s.revision FROM board_items i
             JOIN item_field_revisions s ON s.board_id=i.board_id AND s.item_id=i.id AND s.field='groupId'
             WHERE i.board_id=$1 AND i.id=$2",
            &[&f.board, &item],
        ).unwrap();
        (row.get::<_, i64>(0), row.get::<_, i64>(1))
    };
    let created_id = uuid::Uuid::new_v4();
    let created = c
        .create_main_table_item(f.board, "main", created_id, "New work")
        .unwrap();
    assert_eq!(created.revision, 1);
    assert_eq!(
        group_stamp(created_id),
        (created.revision, created.revision)
    );
    let created_entries = c.item_activity(f.board, created_id).unwrap();
    assert_eq!(created_entries.len(), 1);
    assert_eq!(
        (
            &*created_entries[0].before,
            &*created_entries[0].after,
            created_entries[0].revision
        ),
        ("", "Done", 1)
    );
    assert_eq!(
        c.read_main_table_item(f.board, created_id).unwrap(),
        created
    );
    assert!(
        c.read_main_table(f.board)
            .unwrap()
            .groups()
            .iter()
            .any(|group| group.id() == "reserve"
                && group.items().iter().any(|item| item.id == created_id))
    );

    // The browser's command acknowledgement accepts the authoritative group
    // returned by this same route after an automatic placement.
    let browser_created_id = uuid::Uuid::new_v4();
    let browser_create = boardcraft_client::TableCommand::Create {
        id: browser_created_id,
        group: "main".into(),
        title: "Browser work".into(),
        parent: None,
    };
    let authority = format!("127.0.0.1:{}", host.port);
    let authorization = format!("Bearer {}", token.encoded());
    let response = browser_transport::send(
        host.port,
        "POST",
        &format!("/navigation/boards/{}{}", f.board, browser_create.path()),
        &authority,
        &[("Authorization", &authorization)],
        &browser_create.body().to_string(),
    );
    assert_eq!(response.status, 200);
    let acknowledged: serde_json::Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(acknowledged["group_id"], "reserve");
    assert_eq!(acknowledged["revision"], 1);
    browser_create.acknowledge(f.board, &acknowledged).unwrap();

    let mut moved_rule = created_rule.clone();
    moved_rule.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    moved_rule.name = "Moved work resumes".into();
    moved_rule.definition.trigger.kind = AutomationTriggerKind::ColumnChanged;
    moved_rule.definition.trigger.column_id = Some("Group".into());
    moved_rule.definition.actions[0].value = Some("working".into());
    c.save_automation_rule(f.board, &moved_rule).unwrap();
    let moved = c
        .move_main_table_item(f.board, created_id, "main", created.revision)
        .unwrap();
    assert_eq!(moved.revision, 2);
    assert_eq!(group_stamp(created_id), (moved.revision, moved.revision));
    assert_eq!(c.read_main_table_item(f.board, created_id).unwrap(), moved);
    assert_eq!(
        c.item_activity(f.board, created_id).unwrap(),
        created_entries
    );
    assert!(
        c.read_main_table(f.board)
            .unwrap()
            .groups()
            .iter()
            .any(|group| group.id() == "reserve"
                && group.items().iter().any(|item| item.id == created_id))
    );
    let browser_move = boardcraft_client::TableCommand::Move {
        id: browser_created_id,
        group: "main".into(),
        revision: 1,
    };
    let response = browser_transport::send(
        host.port,
        "PUT",
        &format!("/navigation/boards/{}{}", f.board, browser_move.path()),
        &authority,
        &[("Authorization", &authorization)],
        &browser_move.body().to_string(),
    );
    assert_eq!(response.status, 200);
    let acknowledged: serde_json::Value = serde_json::from_str(&response.body).unwrap();
    assert_eq!(acknowledged["group_id"], "reserve");
    assert_eq!(acknowledged["revision"], 2);
    browser_move.acknowledge(f.board, &acknowledged).unwrap();
    assert_eq!(group_stamp(browser_created_id), (2, 2));

    let mut renamed_rule = moved_rule.clone();
    renamed_rule.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    renamed_rule.name = "Renamed work is stuck".into();
    renamed_rule.definition.trigger.column_id = Some("Name".into());
    renamed_rule.definition.actions.truncate(1);
    renamed_rule.definition.actions[0].value = Some("stuck".into());
    c.save_automation_rule(f.board, &renamed_rule).unwrap();
    let renamed = c
        .rename_main_table_item(
            f.board,
            fixture::SECOND,
            &NameEdit {
                title: "Review renamed after effects".into(),
                revision: 1,
            },
        )
        .unwrap();
    assert_eq!(renamed.revision, 2);
    assert_eq!(renamed.group_id.as_deref(), Some("main"));
    assert_eq!(
        c.read_main_table_item(f.board, fixture::SECOND).unwrap(),
        boardcraft_client::SavedItem {
            group_id: None,
            ..renamed.clone()
        }
    );
    let renamed_entries = c.item_activity(f.board, fixture::SECOND).unwrap();
    assert_eq!(renamed_entries.len(), 2);
    assert!(renamed_entries.iter().all(|entry| entry.revision == 2));
    assert_eq!(
        (
            &*renamed_entries[0].field,
            &*renamed_entries[0].before,
            &*renamed_entries[0].after
        ),
        ("Status", "", "Stuck")
    );

    // Captions are not identities: the Text field and its automatic Status
    // effect can share a title and accepted revision without losing either row.
    let columns = c.read_columns(f.board).unwrap();
    let text_column = uuid::Uuid::new_v4();
    c.create_column(
        f.board,
        &boardcraft_client::CreateColumn {
            preserve_text_on_connect: false,
            connection_config: None,
            id: text_column,
            board_revision: columns.board_revision,
            column_revision: 0,
            title: "Status".into(),
            kind: boardcraft_client::ColumnKind::Text,
            position: 1,
            width: 160,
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
    let mut text_rule = status_rule.clone();
    text_rule.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    text_rule.name = "Text starts work".into();
    text_rule.definition.trigger.column_id = Some(text_column.to_string());
    text_rule.definition.trigger.value = Some("Ready".into());
    text_rule.definition.actions[0].value = Some("working".into());
    c.save_automation_rule(f.board, &text_rule).unwrap();
    let text = c
        .save_cell(
            f.board,
            text_column,
            fixture::SECOND,
            &boardcraft_client::CellEdit {
                revision: 1,
                value: boardcraft_client::CellValue::Text(Some("Ready".into())),
            },
        )
        .unwrap();
    assert_eq!(text.revision, 3);
    let same_revision: Vec<_> = c
        .item_activity(f.board, fixture::SECOND)
        .unwrap()
        .into_iter()
        .filter(|entry| entry.revision == 3)
        .collect();
    assert_eq!(same_revision.len(), 4);
    assert!(same_revision.iter().all(|entry| entry.field == "Status"));
    assert_eq!(
        same_revision
            .iter()
            .map(|entry| entry.id)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    assert_eq!(
        same_revision
            .iter()
            .filter(|entry| entry.before.is_empty() && entry.after == "[]")
            .count(),
        2
    );
    assert!(
        same_revision
            .iter()
            .any(|entry| entry.before.is_empty() && entry.after == "Ready")
    );
    assert!(
        same_revision
            .iter()
            .any(|entry| entry.before == "Stuck" && entry.after == "Done")
    );

    let disabled = c
        .set_automation_rule_enabled(f.board, &saved.id, saved.revision, false)
        .unwrap();
    assert!(!disabled.enabled);
    assert_eq!(disabled.revision, 2);
    assert_eq!(
        c.set_automation_rule_enabled(f.board, &saved.id, saved.revision, false),
        Err(boardcraft_client::EditError::Conflict)
    );
    let archived = c
        .set_automation_rule_archived(f.board, &saved.id, disabled.revision, true)
        .unwrap();
    assert!(archived.archived && !archived.enabled);
    assert_eq!(
        c.list_automation_rules(f.board, true, 0).unwrap()[0].id,
        saved.id
    );
    assert_eq!(catalog.board_name, "Review");
    let mut pending = input.clone();
    pending.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
    pending.name = "Imported assignment".into();
    pending.enabled = false;
    let imported = c.save_automation_rule(f.board, &pending).unwrap();
    let decision = boardcraft_client::ResolveAutomationRule {
        id: imported.id.clone(),
        expected_revision: imported.revision,
        product_column_id: column.to_string(),
        assignee_id: owner.to_string(),
        decision: "Confirm the product trigger".into(),
    };
    assert_eq!(
        c.resolve_automation_rule(f.board, &decision),
        Err(boardcraft_client::EditError::InvalidDraft)
    );
    let mut db = f.connect();
    let id = boardcraft_board::automation::parse_rule_id(&imported.id).unwrap();
    db.execute(
        "UPDATE automations SET disposition='review_required' WHERE id=$1",
        &[&id],
    )
    .unwrap();
    db.execute(
        "UPDATE status_labels SET label='Required' WHERE column_id=$1 AND key='done'",
        &[&column],
    )
    .unwrap();
    db.execute(
        "INSERT INTO board_columns(id,board_id,title,kind,position,legacy_field)
         VALUES($1,$2,'Assigned','people',150,'assigned')",
        &[&uuid::Uuid::new_v4(), &f.board],
    )
    .unwrap();
    let resolved = c.resolve_automation_rule(f.board, &decision).unwrap();
    assert!(!resolved.enabled);
    assert_eq!(resolved.revision, 2);
    assert!(resolved.decision.ends_with(&decision.decision));
    assert_eq!(
        c.resolve_automation_rule(f.board, &decision),
        Err(boardcraft_client::EditError::Conflict)
    );
    s_member_cannot_manage(&f, &saved.id);
}

fn s_member_cannot_manage(f: &fixture::Fixture, id: &str) {
    use boardcraft_account::Role;
    use boardcraft_client::EditClient;
    let member = f.seed_account(
        "automation-reader",
        "automation-reader-password",
        Role::Member,
    );
    {
        let mut db = f.connect();
        let workspace: uuid::Uuid = db
            .query_one(
                "SELECT workspace_id FROM board_policies WHERE board_id=$1",
                &[&f.board],
            )
            .unwrap()
            .get(0);
        db.execute(
            "INSERT INTO workspace_members VALUES($1,$2)",
            &[&workspace, &member],
        )
        .unwrap();
        db.execute(
            "INSERT INTO board_subscribers VALUES($1,$2)",
            &[&f.board, &member],
        )
        .unwrap();
    }
    let host = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let token = boardcraft_account::sign_in(
        &f.schema.config,
        "automation-reader",
        "automation-reader-password",
    )
    .unwrap();
    let c = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert_eq!(
        c.resolve_automation_rule(
            f.board,
            &boardcraft_client::ResolveAutomationRule {
                id: id.into(),
                expected_revision: 1,
                product_column_id: String::new(),
                assignee_id: member.to_string(),
                decision: "Not authorized".into(),
            }
        ),
        Err(boardcraft_client::EditError::PermissionDenied)
    );
    assert!(c.list_automation_rules(f.board, true, 0).is_ok());
    assert_eq!(
        c.set_automation_rule_enabled(f.board, id, 1, true),
        Err(boardcraft_client::EditError::PermissionDenied)
    );
}

#[path = "fixture/board_organization_checks.rs"]
mod board_organization_checks;

#[test]
fn board_organization_round_trips_revisions_and_recovery() {
    board_organization_checks::organization_round_trip();
}
