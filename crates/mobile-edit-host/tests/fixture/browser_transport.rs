use super::{
    fixture::Fixture,
    selection,
    stored_session::{StoredSession, assert_no_session},
};
use boardcraft_account::{Role, Token};
use boardcraft_board::BoardId;
use boardcraft_mobile_edit_client::EditClient;
use boardcraft_mobile_edit_host::Host;
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};

// Raw HTTP permits exercising duplicate fields. Extract just the cookie and
// login result in process. No response/request is formatted on failure.
pub(super) struct Reply {
    pub(super) status: u16,
    access: Option<String>,
    pub(super) cookie: Option<String>,
    pub(super) body: String,
}
pub(super) fn send(
    port: u16,
    method: &str,
    path: &str,
    host: &str,
    fields: &[(&str, &str)],
    body: &str,
) -> Reply {
    // Product reads and writes are GraphQL operations. Fixtures keep naming the
    // operation by the port's pre-migration path; the shared transport table
    // turns that into the same document every client sends.
    let (prefix, route) = match path.strip_prefix("/web/api") {
        Some(route) => ("/web/api", route),
        None => ("", path),
    };
    let Ok(call) = boardcraft_mobile_edit_client::gql::translate_text(
        method,
        route,
        if body.is_empty() { None } else { Some(body) },
    ) else {
        return raw_send(port, method, path, host, fields, body);
    };
    let envelope = serde_json::json!({
        "query": call.document,
        "variables": call.variables,
    })
    .to_string();
    // A translated operation always travels as POST. Browser requests need the
    // same origin the session was issued against, even when the pre-migration
    // GET did not have to send one.
    let mut translated = fields
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect::<Vec<_>>();
    if prefix == "/web/api"
        && method.eq_ignore_ascii_case("GET")
        && !translated
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("Origin"))
    {
        translated.push(("Origin".to_string(), format!("http://{host}")));
    }
    let translated: Vec<(&str, &str)> = translated
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let reply = raw_send(
        port,
        "POST",
        &format!("{prefix}/graphql"),
        host,
        &translated,
        &envelope,
    );
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&reply.body) else {
        return reply;
    };
    if let Some(errors) = parsed.get("errors").and_then(serde_json::Value::as_array)
        && let Some(error) = errors.first()
    {
        let extensions = error.get("extensions");
        let status = extensions
            .and_then(|extensions| extensions.get("http"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(500) as u16;
        let body = extensions
            .and_then(|extensions| extensions.get("code"))
            .and_then(serde_json::Value::as_str)
            .map(|code| format!(r#"{{"code":"{code}"}}"#))
            .unwrap_or_default();
        return Reply {
            status,
            access: None,
            cookie: reply.cookie,
            body,
        };
    }
    let payload = parsed
        .get("data")
        .and_then(|data| data.get(call.field))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let payload = if call.field == "navigation" {
        payload
            .get("boards")
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    } else if call.field == "board" {
        if route
            .trim_matches('/')
            .split('/')
            .next()
            .is_some_and(|part| part == "navigation")
        {
            grouped_board_payload(&payload)
        } else {
            payload.get("items").cloned().unwrap_or(payload)
        }
    } else {
        payload
    };
    let payload = match payload {
        serde_json::Value::String(text) => {
            serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text))
        }
        payload => payload,
    };
    let payload = cell_payloads_to_client_wire(snake_case_keys(payload));
    let payload = serde_json::to_string(&payload).unwrap_or_else(|_| "null".into());
    let access = parsed
        .get("extensions")
        .and_then(|extensions| extensions.get("boardcraft"))
        .and_then(|boardcraft| boardcraft.get("editable"))
        .and_then(serde_json::Value::as_bool)
        .map(|editable| {
            if editable {
                "edit".to_owned()
            } else {
                "read".to_owned()
            }
        });
    Reply {
        status: 200,
        access,
        cookie: reply.cookie,
        body: payload,
    }
}

fn grouped_board_payload(snapshot: &serde_json::Value) -> serde_json::Value {
    let Some(groups) = snapshot.get("groups").and_then(serde_json::Value::as_array) else {
        return serde_json::Value::Null;
    };
    let items = snapshot
        .get("items")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    serde_json::Value::Array(
        groups
            .iter()
            .map(|group| {
                let group_id = group.get("id");
                let group_items = items
                    .iter()
                    .filter(|item| item.get("groupId") == group_id)
                    .map(|item| {
                        serde_json::json!({
                            "id": item["id"],
                            "title": item["name"],
                            "revision": item["revision"],
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "id": group["id"],
                    "name": group["name"],
                    "colour": group["color"],
                    "revision": group["revision"],
                    "collapsed": group["collapsed"],
                    "items": group_items,
                })
            })
            .collect(),
    )
}

fn snake_case_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(snake_case_keys).collect())
        }
        serde_json::Value::String(value) if value.starts_with("__boardcraft_json__") => {
            let encoded = &value["__boardcraft_json__".len()..];
            serde_json::from_str(encoded)
                .map(snake_case_keys)
                .unwrap_or(serde_json::Value::String(value))
        }
        serde_json::Value::Object(values) => {
            let mut values: serde_json::Map<String, serde_json::Value> = values
                .into_iter()
                .map(|(key, value)| (camel_to_snake(&key), snake_case_keys(value)))
                .collect();
            // Reads do not carry a group on SavedItem; the create receipt does.
            if values.get("group_id") == Some(&serde_json::Value::Null) {
                values.remove("group_id");
            }
            serde_json::Value::Object(values)
        }
        value => value,
    }
}

fn cell_payloads_to_client_wire(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(values) => serde_json::Value::Array(
            values
                .into_iter()
                .map(cell_payloads_to_client_wire)
                .collect(),
        ),
        serde_json::Value::Object(object) => {
            let mut object: serde_json::Map<String, serde_json::Value> = object
                .into_iter()
                .map(|(key, value)| (key, cell_payloads_to_client_wire(value)))
                .collect();
            if let (Some(serde_json::Value::String(_)), Some(serde_json::Value::Object(payload))) =
                (object.get("kind").cloned(), object.get("value").cloned())
                && let Some(name) = payload
                    .get("__typename")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            {
                let mut payload = payload;
                payload.remove("__typename");
                let converted = match name.as_str() {
                    "TextCellValue" => payload.remove("text").unwrap_or(serde_json::Value::Null),
                    "FilesCellValue" => payload.remove("count").unwrap_or(serde_json::Value::Null),
                    "CheckboxCellValue" => {
                        payload.remove("checked").unwrap_or(serde_json::Value::Null)
                    }
                    _ => serde_json::Value::Object(payload),
                };
                object.insert("value".into(), converted);
            }
            serde_json::Value::Object(object)
        }
        value => value,
    }
}

fn camel_to_snake(key: &str) -> String {
    let mut result = String::with_capacity(key.len());
    for character in key.chars() {
        if character.is_ascii_uppercase() {
            result.push('_');
            result.push(character.to_ascii_lowercase());
        } else {
            result.push(character);
        }
    }
    result
}

fn raw_send(
    port: u16,
    method: &str,
    path: &str,
    host: &str,
    fields: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
    write!(s,"{method} {path} HTTP/1.0\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",body.len()).unwrap();
    for (k, v) in fields {
        write!(s, "{k}: {v}\r\n").unwrap();
    }
    write!(s, "\r\n{body}").unwrap();
    let mut response = String::new();
    s.take(65536).read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut cookie = None;
    let mut access = None;
    for (k, v) in head.lines().filter_map(|h| h.split_once(':')) {
        assert!(
            !k.eq_ignore_ascii_case("Location")
                && !k.to_ascii_lowercase().starts_with("access-control-allow-")
        );
        if k.eq_ignore_ascii_case("Set-Cookie") {
            assert!(cookie.replace(v.trim().to_owned()).is_none());
        }
        if k.eq_ignore_ascii_case("boardcraft-board-access") {
            access = Some(v.trim().to_owned());
        }
    }
    Reply {
        status,
        access,
        cookie,
        body: body.to_owned(),
    }
}

#[test]
fn disposable_viewer_opens_review_on_independent_visits() {
    use boardcraft_mobile_edit_client::{DISPOSABLE_VIEWER, VIEWER_BOARD_PATH};
    use boardcraft_mobile_edit_host::REVIEW_OWNER;
    use uuid::Uuid;
    let f = Fixture::start();
    let board = BoardId::new(f.board).unwrap();
    let dist = tempfile::tempdir().unwrap();
    for name in ["index.html", "shell.wasm", "shell.js"] {
        std::fs::write(dist.path().join(name), []).unwrap();
    }
    let entry = format!("/web/api{VIEWER_BOARD_PATH}");
    let path = format!("/web/api/navigation/boards/{}", f.board);
    let get = |host: &Host, path: &str| {
        let authority = format!("127.0.0.1:{}", host.port);
        send(
            host.port,
            "GET",
            path,
            &authority,
            &[("Boardcraft-Web", DISPOSABLE_VIEWER)],
            "",
        )
    };
    for normal in [
        Host::start_web_api(&f.schema.config, board).unwrap(),
        Host::start_web(&f.schema.config, board, dist.path()).unwrap(),
    ] {
        assert_eq!(get(&normal, &entry).status, 404);
        assert_eq!(get(&normal, &path).status, 401);
    }

    let host = Host::start_disposable_viewer(&f.schema.config, board, dist.path()).unwrap();
    let mut db = f.connect();
    let workspace = Uuid::new_v4();
    db.execute("INSERT INTO workspaces(id,creator_id,name,position,active,is_open) VALUES ($1,$2,'Review',0,true,false)", &[&workspace,&REVIEW_OWNER]).unwrap();
    db.execute("INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active) VALUES ($1,$2,'Review',0,'private',$3,true)", &[&f.board,&workspace,&REVIEW_OWNER]).unwrap();
    let item = Uuid::new_v4();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    for visit in 0..2 {
        let landing = get(&host, &entry);
        assert_eq!(landing.status, 200);
        assert_eq!(
            serde_json::from_str::<Uuid>(&landing.body).unwrap(),
            f.board
        );
        assert!(landing.cookie.is_none());
        let reply = get(&host, &path);
        assert_eq!((reply.status, reply.access.as_deref()), (200, Some("edit")));
        assert!(reply.cookie.is_none());
        if visit == 0 {
            let body =
                serde_json::json!({"id":item,"group_id":"main","title":"Sketch"}).to_string();
            let create = |origin| {
                send(
                    host.port,
                    "POST",
                    &format!("{path}/items"),
                    &authority,
                    &[("Origin", origin), ("Boardcraft-Web", DISPOSABLE_VIEWER)],
                    &body,
                )
                .status
            };
            assert_eq!(create("http://localhost"), 403);
            assert_eq!(create(&origin), 200);
        } else {
            let groups: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
            assert!(
                groups[0]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["id"] == item.to_string())
            );
        }
    }
    let creator: Uuid = db
        .query_one("SELECT created_by FROM board_items WHERE id=$1", &[&item])
        .unwrap()
        .get(0);
    assert_eq!(creator, REVIEW_OWNER);
    assert_no_session(&f);
}

pub(super) fn groups() {
    use selection::SELECTED;
    use serde_json::{Value, json};
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let member = f.seed_account("reader", &password, Role::Member);
    let catalog = selection::Catalog::new(&f, member);
    selection::seed_groups(&f);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let call = |method: &str, path: &str, fields: &[(&str, &str)], body: &str| {
        send(host.port, method, path, &authority, fields, body)
    };
    let login = call(
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"reader","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let session = StoredSession::only(&f, member);
    let path = format!("/web/api/navigation/boards/{SELECTED}");
    for half in [&pair[0..1], &pair[1..2]] {
        let reply = call("GET", &path, half, "");
        assert!(matches!(reply.status, 401 | 403) && reply.body.is_empty());
    }
    let row = |n, title| json!({"id":Uuid::from_u128(n),"title":title,"revision":1});
    let get_name = |item: Uuid| call("GET", &format!("{path}/items/{item}/name"), &pair, "");
    let second_ink = Uuid::from_u128(59);
    // The shared workspace uses the same recipient/activity routes on wasm.
    let activity = format!("/web/api/navigation/activity/{SELECTED}/{second_ink}");
    let inbox_path = "/web/api/navigation/notifications";
    for auxiliary in [activity.as_str(), inbox_path] {
        assert_eq!(call("GET", auxiliary, &pair, "").status, 200);
        assert!(matches!(
            call("GET", auxiliary, &pair[..1], "").status,
            401 | 403
        ));
    }
    let inbox: boardcraft_mobile_edit_client::NotificationInbox =
        serde_json::from_str(&call("GET", inbox_path, &pair, "").body).unwrap();
    assert_eq!(inbox.unread, 0);
    assert_eq!(
        call(
            "POST",
            "/web/api/navigation/notifications/read-all",
            &pair,
            "null"
        )
        .status,
        403
    );
    assert_eq!(
        call(
            "POST",
            "/web/api/navigation/notifications/read-all",
            &[pair[0], pair[1], ("Origin", &origin)],
            "null"
        )
        .status,
        200
    );
    let expected = json!([
        {"id":"g-90","name":"Work","colour":"#579bfc","revision":1,"collapsed":false,"items":[row(73,"Sketch"),row(61,"Ink")]},
        {"id":"g-10","name":"Reserve","colour":"#579bfc","revision":1,"collapsed":false,"items":[]},
        {"id":"g-20","name":"Work","colour":"#579bfc","revision":1,"collapsed":false,"items":[row(59,"Ink")]}
    ]);
    for (role, hint) in [("viewer", "read"), ("member", "edit")] {
        f.connect()
            .execute("UPDATE accounts SET role=$2 WHERE id=$1", &[&member, &role])
            .unwrap();
        let reply = call("GET", &path, &pair, "");
        assert_eq!((reply.status, reply.access.as_deref()), (200, Some(hint)));
        assert_eq!(
            serde_json::from_str::<Value>(&reply.body).unwrap(),
            expected
        );
        let name = get_name(second_ink);
        assert_eq!((name.status, name.access.as_deref()), (200, Some(hint)));
        assert_eq!(
            serde_json::from_str::<Value>(&name.body).unwrap(),
            json!({"id":second_ink,"title":"Ink","revision":1,"parent_item_id":null,"update_count":0})
        );
    }
    // An ID on the other board cannot be read through this board's grant.
    assert_eq!(get_name(super::fixture::FIRST).status, 404);
    let deny_put = |id| {
        let reply = call(
            "PUT",
            &format!("{path}/items/{}/name", Uuid::from_u128(id)),
            &[pair[0], pair[1], ("Origin", &origin)],
            r#"{"revision":1,"title":"Coral"}"#,
        );
        assert!(reply.status == 404 && reply.body.is_empty());
    };
    deny_put(57);
    let active = |board: Uuid, group: &str, value: bool| {
        assert_eq!(
            f.connect()
                .execute(
                    "UPDATE board_groups SET active=$3 WHERE board_id=$1 AND id=$2",
                    &[&board, &group, &value]
                )
                .unwrap(),
            1
        )
    };
    active(SELECTED, "g-20", false);
    deny_put(59);
    assert_eq!(get_name(second_ink).status, 404);
    active(SELECTED, "g-20", true);
    catalog.membership(&f, false);
    assert_eq!(call("GET", &path, &pair, "").status, 403);
    assert_eq!(get_name(second_ink).status, 403);
    assert_eq!(call("GET", &activity, &pair, "").status, 403);
    catalog.membership(&f, true);
    assert!(StoredSession::only(&f, member) == session);
    let native = boardcraft_account::sign_in(&f.schema.config, "reader", &password).unwrap();
    let client = EditClient::with_bearer(host.port, native.encoded()).unwrap();
    let selected = client.read_selected_board(SELECTED).unwrap();
    assert_eq!(selected.iter().map(|r| (r.id.as_u128(), r.title.as_str(), r.revision)).collect::<Vec<_>>(),
        [(73, "Sketch", 1), (61, "Ink", 1), (59, "Ink", 1)]);
    assert!(selected.iter().all(|r| r.parent_item_id.is_none() && r.update_count == 0));
    active(f.board, "main", false);
    assert!(client.read(f.board).unwrap().is_empty());
    assert_eq!(
        client.rename(
            f.board,
            super::fixture::SECOND,
            &boardcraft_mobile_edit_client::NameEdit {
                revision: 1,
                title: "Coral".into()
            }
        ),
        Err(boardcraft_mobile_edit_client::EditError::Missing)
    );
    active(f.board, "main", true);
    catalog.check_grants(&f, true);
    selection::check_groups(&f, false);
}

#[test]
fn browser_status_set_replace_clear_reload_and_access() {
    use boardcraft_mobile_edit_client::{StatusCell, StatusTable};
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;

    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let member = f.seed_account("reader", &password, Role::Member);
    let catalog = selection::Catalog::new(&f, member);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let call = |method: &str, path: &str, fields: &[(&str, &str)], body: &str| {
        send(host.port, method, path, &authority, fields, body)
    };
    let login = call(
        "POST",
        "/web/api/session",
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"reader","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!("/web/api/navigation/status/{SELECTED}");
    let read = || {
        let reply = call("GET", &path, &pair, "");
        assert_eq!(reply.status, 200);
        serde_json::from_str::<StatusTable>(&reply.body).unwrap()
    };
    let table = read();
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{}/{item}", table.column_id);
    let write = |revision, value: Option<&str>| {
        call(
            "PUT",
            &cell_path,
            &[pair[0], pair[1], ("Origin", &origin)],
            &json!({"revision":revision,"value":value}).to_string(),
        )
    };
    assert_eq!(call("GET", &path, &pair[..1], "").status, 401);
    assert_eq!(
        call("PUT", &cell_path, &pair, r#"{"revision":0,"value":"done"}"#).status,
        403
    );
    assert!(table.cells.iter().all(|cell| cell.revision == 1));
    assert_eq!(write(0, Some("done")).status, 409);
    assert_eq!(write(2, Some("done")).status, 409);
    for (revision, value) in [(1, Some("done")), (2, Some("stuck")), (3, None)] {
        let reply = write(revision, value);
        assert_eq!(reply.status, 200);
        let saved: StatusCell = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(
            (saved.item_id, saved.revision, saved.value.as_deref()),
            (item, revision + 1, value)
        );
        assert_eq!(
            read().cells.iter().find(|c| c.item_id == item),
            Some(&saved)
        );
        let repeated = write(revision, value);
        assert_eq!(repeated.status, 200);
        assert_eq!(
            serde_json::from_str::<StatusCell>(&repeated.body).unwrap(),
            saved
        );
    }
    assert_eq!(write(4, Some("unknown")).status, 422);
    assert_eq!(write(1, None).status, 200);
    let unchanged = read()
        .cells
        .into_iter()
        .find(|c| c.item_id == item)
        .unwrap();
    assert_eq!((unchanged.revision, unchanged.value), (4, None));
    // A Status edit advances the same revision read by the name/lifecycle UI.
    let row = f
        .connect()
        .query_one(
            "SELECT revision,title FROM board_items WHERE id=$1",
            &[&item],
        )
        .unwrap();
    assert_eq!(
        (row.get::<_, i64>(0), row.get::<_, String>(1)),
        (4, "Ink".into())
    );
    // Each selected item accepts the scalar value against its own known
    // baseline; a stale positive revision also replaces the previous value.
    let captured = read();
    let sibling = Uuid::from_u128(73);
    let sibling_cell = captured
        .cells
        .iter()
        .find(|c| c.item_id == sibling)
        .unwrap();
    let sibling_path = format!("{path}/{}/{sibling}", table.column_id);
    assert_eq!(write(1, Some("done")).status, 200);
    assert_eq!(write(1, Some("stuck")).status, 200);
    let saved = call(
        "PUT",
        &sibling_path,
        &[pair[0], pair[1], ("Origin", &origin)],
        &json!({"revision":sibling_cell.revision,"value":"stuck"}).to_string(),
    );
    assert_eq!(saved.status, 200);
    let after = read();
    let replaced = after.cells.iter().find(|c| c.item_id == item).unwrap();
    let successful = after.cells.iter().find(|c| c.item_id == sibling).unwrap();
    assert_eq!(
        (replaced.revision, replaced.value.as_deref()),
        (6, Some("stuck"))
    );
    assert_eq!(
        (successful.revision, successful.value.as_deref()),
        (2, Some("stuck"))
    );
    assert_eq!(write(replaced.revision, Some("stuck")).status, 200);
    let reopened = read();
    assert!(
        reopened
            .cells
            .iter()
            .filter(|c| [item, sibling].contains(&c.item_id))
            .all(|c| c.value.as_deref() == Some("stuck"))
    );
    assert_eq!(
        reopened
            .cells
            .iter()
            .find(|c| c.item_id == sibling)
            .unwrap()
            .revision,
        2
    );
    let activity = format!("/web/api/navigation/activity/{SELECTED}/{item}");
    let reply = call("GET", &activity, &pair, "");
    assert_eq!(reply.status, 200);
    let history: Vec<boardcraft_mobile_edit_client::ActivityEntry> =
        serde_json::from_str(&reply.body).unwrap();
    assert_eq!(history.len(), 5);
    assert_eq!(
        (
            &*history[0].field,
            &*history[0].before,
            &*history[0].after,
            history[0].revision
        ),
        ("Status", "Done", "Stuck", 6)
    );
    f.connect()
        .execute("UPDATE accounts SET role='viewer' WHERE id=$1", &[&member])
        .unwrap();
    assert_eq!(read().column_id, table.column_id);
    assert_eq!(write(3, Some("done")).status, 403);
    f.connect()
        .execute("UPDATE accounts SET role='member' WHERE id=$1", &[&member])
        .unwrap();
    catalog.membership(&f, false);
    assert_eq!(call("GET", &path, &pair, "").status, 403);
    assert_eq!(write(3, Some("done")).status, 403);
    catalog.membership(&f, true);
    assert_eq!(read().column_id, table.column_id);
    f.connect()
        .execute(
            "DELETE FROM account_sessions WHERE account_id=$1",
            &[&member],
        )
        .unwrap();
    assert_eq!(call("GET", &path, &pair, "").status, 401);
}

#[test]
fn browser_typed_text_columns_share_values_and_reject_unbound_writes() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, TypedCell,
    };
    use selection::{SELECTED, SIBLING};
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("text-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"text-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let initial = read();
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Notes".into(),
        kind: ColumnKind::Text,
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
    let body = serde_json::to_string(&input).unwrap();
    assert_eq!(
        send(host.port, "POST", &path, &authority, &pair, &body).status,
        403
    );
    let response = send(
        host.port,
        "POST",
        &path,
        &authority,
        &[pair[0], pair[1], ("Origin", &origin)],
        &body,
    );
    assert_eq!(response.status, 200);
    assert_eq!(read().columns.len(), 2);
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let write = |edit: &CellEdit| {
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            &serde_json::to_string(edit).unwrap(),
        )
    };
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            r#"{"revision":1,"value":{"kind":"text"}}"#
        )
        .status,
        400
    );
    let edit = CellEdit {
        revision: 1,
        value: CellValue::Text(Some("  browser text\n🪴  ".into())),
    };
    let response = write(&edit);
    assert_eq!(response.status, 200);
    let saved: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!((saved.revision, saved.value.clone()), (2, edit.value));
    let token = boardcraft_account::sign_in(&f.schema.config, "text-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&saved)
    );
    native
        .save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Text(Some("native replacement".into())),
            },
        )
        .unwrap();
    assert_eq!(
        write(&CellEdit {
            revision: 4,
            value: CellValue::Text(None)
        })
        .status,
        409
    );
    let cleared = write(&CellEdit {
        revision: 1,
        value: CellValue::Text(None),
    });
    assert_eq!(cleared.status, 200);
    let cleared: TypedCell = serde_json::from_str(&cleared.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (4, CellValue::Text(None))
    );
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    assert_eq!(
        write(&CellEdit {
            revision: 1,
            value: CellValue::Status(Some("done".into()))
        })
        .status,
        422
    );
    let before_update = read();
    let definition = before_update
        .columns
        .iter()
        .find(|definition| definition.id == column)
        .unwrap();
    let update = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        board_revision: before_update.board_revision,
        column_revision: definition.revision,
        title: "Reviewed Notes".into(),
        width: 224,
        ..input
    };
    let response = send(
        host.port,
        "POST",
        &path,
        &authority,
        &[pair[0], pair[1], ("Origin", &origin)],
        &serde_json::to_string(&update).unwrap(),
    );
    assert_eq!(response.status, 200);
    let updated = read();
    assert_eq!(updated.cells, before_update.cells);
    assert!(
        updated
            .columns
            .iter()
            .any(|definition| definition.id == column
                && definition.title == "Reviewed Notes"
                && definition.width == 224
                && definition.revision == 2)
    );
    let wrong_board = format!("/web/api/navigation/columns/{SIBLING}/{column}/{item}");
    assert_eq!(
        send(
            host.port,
            "PUT",
            &wrong_board,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            &serde_json::to_string(&CellEdit {
                revision: 1,
                value: CellValue::Text(None)
            })
            .unwrap()
        )
        .status,
        404
    );
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(
        write(&CellEdit {
            revision: 4,
            value: CellValue::Text(None)
        })
        .status,
        403
    );
}

#[test]
fn browser_typed_long_text_preserves_multiline_and_requires_bound_typed_writes() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("long-text-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"long-text-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
        column_revision: 0,
        title: "Long text".into(),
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
    let created = send(
        host.port,
        "POST",
        &path,
        &authority,
        &[pair[0], pair[1], ("Origin", &origin)],
        &serde_json::to_string(&input).unwrap(),
    );
    assert_eq!(created.status, 200);
    assert!(
        read()
            .columns
            .iter()
            .any(|definition| definition.id == column && definition.kind == ColumnKind::LongText)
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| {
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            body,
        )
    };
    for value in [
        json!({"kind":"long_text"}),
        json!({"kind":"long_text","value":false}),
        json!({"kind":"long_text","value":"raw","text":"mixed"}),
        json!({"kind":"longtext","value":"raw"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    let write = |value: Option<&str>, revision| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::LongText(value.map(str::to_owned)),
            })
            .unwrap(),
        )
    };
    let empty = write(Some(""), 1);
    assert_eq!(empty.status, 200);
    let empty: TypedCell = serde_json::from_str(&empty.body).unwrap();
    assert_eq!(empty.value, CellValue::LongText(Some(String::new())));
    let raw = "  browser\r\nsecond\n\n\t😀  ";
    let response = write(Some(raw), 1);
    assert_eq!(response.status, 200);
    let saved = serde_json::from_str::<TypedCell>(&response.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(saved.value, CellValue::LongText(Some(raw.into())));
    let accepted = read();
    assert_eq!(
        write(Some(&format!("{}😀", "a".repeat(999))), 1).status,
        500
    );
    assert_eq!(read(), accepted);
    let token =
        boardcraft_account::sign_in(&f.schema.config, "long-text-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&saved)
    );
    assert_eq!(write(None, saved.revision + 1).status, 409);
    assert_eq!(write(Some(&"😀".repeat(50_001)), 1).status, 422);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":raw}}).to_string()).status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    let edit = serde_json::to_string(&CellEdit {
        revision: 1,
        value: CellValue::LongText(None),
    })
    .unwrap();
    assert_eq!(
        send(host.port, "PUT", &cell_path, &authority, &pair, &edit).status,
        403
    );
    let cleared = write(None, 1);
    assert_eq!(cleared.status, 200);
    let cleared: TypedCell = serde_json::from_str(&cleared.body).unwrap();
    assert_eq!(cleared.value, CellValue::LongText(None));
    assert!(read().cells.contains(&cleared));
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(Some(raw), 1).status, 403);
}

#[test]
fn browser_typed_number_columns_preserve_digits_and_require_bound_typed_writes() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("number-owner", &password, Role::Owner);
    let _catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"number-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let response = send(host.port, "GET", &path, &authority, &pair, "");
    assert_eq!(response.status, 200);
    let initial: ColumnTable = serde_json::from_str(&response.body).unwrap();
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Numbers".into(),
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
    };
    let response = send(
        host.port,
        "POST",
        &path,
        &authority,
        &headers,
        &serde_json::to_string(&input).unwrap(),
    );
    assert_eq!(response.status, 200);
    let created = serde_json::from_str::<ColumnTable>(&response.body)
        .unwrap()
        .checked()
        .unwrap();
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column && definition.kind == ColumnKind::Number)
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for body in [
        r#"{"revision":1,"value":{"kind":"number"}}"#,
        r#"{"revision":1,"value":{"kind":"number","value":9007199254740993}}"#,
    ] {
        assert_eq!(write(body).status, 400);
    }
    let exact = "0.1234567890123456789012345678";
    let edit = CellEdit {
        revision: 1,
        value: CellValue::Number(Some(exact.into())),
    };
    let body = serde_json::to_string(&edit).unwrap();
    assert_eq!(
        send(host.port, "PUT", &cell_path, &authority, &pair, &body).status,
        403
    );
    let response = write(&body);
    assert_eq!(response.status, 200);
    let saved: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!((saved.revision, saved.value.clone()), (2, edit.value));
    let token = boardcraft_account::sign_in(&f.schema.config, "number-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&saved)
    );
    let large = native
        .save_cell(
            SELECTED,
            column,
            item,
            &CellEdit {
                revision: 1,
                value: CellValue::Number(Some("9007199254740993".into())),
            },
        )
        .unwrap();
    assert_eq!(
        (large.revision, large.value),
        (3, CellValue::Number(Some("9007199254740993".into())))
    );
    let scaled = write(r#"{"revision":1,"value":{"kind":"number","value":"9007199254740993.0"}}"#);
    assert_eq!(scaled.status, 200);
    let scaled: TypedCell = serde_json::from_str(&scaled.body).unwrap();
    assert_eq!(
        (scaled.revision, scaled.value),
        (4, CellValue::Number(Some("9007199254740993.0".into())))
    );
    let durable = send(host.port, "GET", &path, &authority, &pair, "");
    assert_eq!(durable.status, 200);
    let durable: ColumnTable = serde_json::from_str(&durable.body).unwrap();
    assert!(durable.cells.iter().any(|cell| cell.column_id == column
        && cell.item_id == item
        && cell.revision == 4
        && cell.value == CellValue::Number(Some("9007199254740993".into()))));
    assert_eq!(native.item_activity(SELECTED, item).unwrap().len(), 4);
    assert_eq!(
        write(r#"{"revision":5,"value":{"kind":"number","value":null}}"#).status,
        409
    );
    assert_eq!(
        write(r#"{"revision":1,"value":{"kind":"text","value":"2"}}"#).status,
        422
    );
    for (value, code, expected) in [
        (
            "1e3",
            "number_format",
            boardcraft_mobile_edit_client::EditError::NumberFormat,
        ),
        (
            "0.00000000000000000000000000001",
            "number_inexact",
            boardcraft_mobile_edit_client::EditError::NumberInexact,
        ),
    ] {
        let response =
            write(&json!({"revision":1,"value":{"kind":"number","value":value}}).to_string());
        assert_eq!(response.status, 422);
        assert!(response.body.len() <= 128);
        assert_eq!(response.body, json!({"code":code}).to_string());
        assert_eq!(
            boardcraft_mobile_edit_client::EditError::from_validation_body(&response.body),
            expected
        );
        assert!(
            native
                .read_columns(SELECTED)
                .unwrap()
                .cells
                .iter()
                .any(|cell| cell.column_id == column
                    && cell.item_id == item
                    && cell.revision == 4
                    && cell.value == CellValue::Number(Some("9007199254740993".into())))
        );
    }
    let response = write(r#"{"revision":1,"value":{"kind":"number","value":null}}"#);
    assert_eq!(response.status, 200);
    let cleared: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::Number(None))
    );
    let read = send(host.port, "GET", &path, &authority, &pair, "");
    assert_eq!(read.status, 200);
    assert_eq!(
        serde_json::from_str::<ColumnTable>(&read.body).unwrap(),
        native.read_columns(SELECTED).unwrap()
    );
    let entries = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 5);
    assert!(
        entries
            .iter()
            .any(|entry| entry.before == exact && entry.after == "9007199254740993")
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.before == "9007199254740993" && entry.after.is_empty())
    );
}

#[test]
fn browser_typed_rating_requires_explicit_typed_values_and_keeps_accepted_scale() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("rating-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"rating-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| {
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            body,
        )
    };
    for value in [
        json!({"kind":"rating"}),
        json!({"kind":"rating","value":3}),
        json!({"kind":"rating","value":false}),
        json!({"kind":"rating","value":{}}),
        json!({"kind":"rating","value":"3","number":"3"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    assert_eq!(
        raw_write(r#"{"revision":1,"value":{"kind":"rating","value":"3","value":null}}"#).status,
        400
    );
    let write = |value: Option<&str>, revision| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Rating(value.map(str::to_owned)),
            })
            .unwrap(),
        )
    };
    let first_clear = write(None, 1);
    assert_eq!(first_clear.status, 200);
    let first_clear: TypedCell = serde_json::from_str(&first_clear.body).unwrap();
    assert_eq!(
        (first_clear.revision, first_clear.value),
        (2, CellValue::Rating(None))
    );
    let selected = write(Some("3"), 1);
    assert_eq!(selected.status, 200);
    let selected = serde_json::from_str::<TypedCell>(&selected.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(selected.value.rating_stars(), Some(3));
    let scaled = write(Some("3.00"), 1);
    assert_eq!(scaled.status, 200);
    let scaled = serde_json::from_str::<TypedCell>(&scaled.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (scaled.revision, scaled.value),
        (4, CellValue::Rating(Some("3.00".into())))
    );
    assert!(read().cells.iter().any(|cell| cell.column_id == column
        && cell.item_id == item
        && cell.revision == 4
        && cell.value == CellValue::Rating(Some("3".into()))));
    for value in ["0", "6", "2.5"] {
        let rejected = write(Some(value), 1);
        assert_eq!(rejected.status, 422);
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::InvalidDraft
        );
    }
    let malformed = write(Some("1e0"), 1);
    assert_eq!(malformed.status, 422);
    assert_eq!(
        EditError::from_validation_body(&malformed.body),
        EditError::NumberFormat
    );
    let inexact = write(Some("1.00000000000000000000000000001"), 1);
    assert_eq!(inexact.status, 422);
    assert_eq!(
        EditError::from_validation_body(&inexact.body),
        EditError::NumberInexact
    );
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"number","value":"3"}}).to_string()).status,
        422
    );
    assert_eq!(write(None, 5).status, 409);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &pair,
            &json!({"revision":1,"value":{"kind":"rating","value":null}}).to_string()
        )
        .status,
        403
    );
    let cleared = write(None, 1);
    assert_eq!(cleared.status, 200);
    let cleared: TypedCell = serde_json::from_str(&cleared.body).unwrap();
    assert_eq!(cleared.value, CellValue::Rating(None));
    let token = boardcraft_account::sign_in(&f.schema.config, "rating-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(Some("1"), 1).status, 403);
}

#[test]
fn browser_typed_hour_preserves_minutes_and_rejects_malformed_or_inexact_frames() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("hour-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"hour-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &headers,
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for value in [
        json!({"kind":"hour"}),
        json!({"kind":"hour","value":12}),
        json!({"kind":"hour","value":false}),
        json!({"kind":"hour","value":{"time":"12:00"}}),
        json!({"kind":"hour","value":"12:00","text":"mixed"}),
        json!({"kind":"time","value":"12:00"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    assert_eq!(
        raw_write(r#"{"revision":1,"value":{"kind":"hour","value":"12:00","value":null}}"#).status,
        400
    );
    let write = |revision, value: Option<&str>| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Hour(value.map(str::to_owned)),
            })
            .unwrap(),
        )
    };
    let clear = write(1, None);
    assert_eq!(clear.status, 200);
    let clear = serde_json::from_str::<TypedCell>(&clear.body).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Hour(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, None).body).unwrap(),
        clear
    );
    for (value, revision) in [("00:00", 3), ("23:59", 4)] {
        let accepted = write(1, Some(value));
        assert_eq!(accepted.status, 200);
        let accepted = serde_json::from_str::<TypedCell>(&accepted.body)
            .unwrap()
            .checked()
            .unwrap();
        assert_eq!(
            (accepted.revision, accepted.value.clone()),
            (revision, CellValue::Hour(Some(value.into())))
        );
        assert_eq!(
            serde_json::from_str::<TypedCell>(&write(1, Some(value)).body).unwrap(),
            accepted
        );
    }
    let token = boardcraft_account::sign_in(&f.schema.config, "hour-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 4);
    let accepted = read();
    for value in [
        "",
        "0:00",
        "24:00",
        "12:60",
        "12:00:00",
        " 12:00",
        "12:00 ",
        "１２:００",
    ] {
        let rejected = write(1, Some(value));
        assert_eq!(rejected.status, 422);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rejected.body).unwrap(),
            json!({"code":"hour_format"})
        );
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::HourFormat
        );
    }
    let oversized_invalid = write(1, Some(&"1".repeat(100_001)));
    assert_eq!(oversized_invalid.status, 422);
    assert_eq!(
        EditError::from_validation_body(&oversized_invalid.body),
        EditError::HourFormat
    );
    assert_eq!(write(0, None).status, 409);
    assert_eq!(write(5, None).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":"12:00"}}).to_string())
            .status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &pair,
            &json!({"revision":1,"value":{"kind":"hour","value":null}}).to_string()
        )
        .status,
        403
    );
    assert_eq!(read(), accepted);
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    let cleared = write(1, None);
    assert_eq!(cleared.status, 200);
    let cleared = serde_json::from_str::<TypedCell>(&cleared.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::Hour(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, None).body).unwrap(),
        cleared
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap().len(), 5);
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(1, Some("12:00")).status, 403);
}

#[test]
fn browser_typed_phone_preserves_strict_pairs_country_and_typed_rejections() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, PhoneValue,
        TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("phone-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"phone-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &headers,
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for value in [
        json!({"kind":"phone"}),
        json!({"kind":"phone","value":"1"}),
        json!({"kind":"phone","value":1}),
        json!({"kind":"phone","value":false}),
        json!({"kind":"phone","value":{"number":"1"}}),
        json!({"kind":"phone","value":{"number":null,"country":null}}),
        json!({"kind":"phone","value":{"number":"1","country":false}}),
        json!({"kind":"phone","value":{"number":"1","country":null,"label":"x"}}),
        json!({"kind":"phone","value":null,"text":"x"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    for body in [
        r#"{"revision":1,"value":{"kind":"phone","value":{"number":"1","number":"2","country":null}}}"#,
        r#"{"revision":1,"value":{"kind":"phone","value":{"number":"1","country":null,"country":"AU"}}}"#,
        r#"{"revision":1,"value":{"kind":"phone","value":null,"value":null}}"#,
    ] {
        assert_eq!(raw_write(body).status, 400);
    }
    let write = |revision, number: Option<&str>, country: Option<&str>| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Phone(
                    number.map(|v| PhoneValue::new(v.into(), country.map(str::to_owned))),
                ),
            })
            .unwrap(),
        )
    };
    let clear = write(1, None, None);
    assert_eq!(clear.status, 200);
    let clear = serde_json::from_str::<TypedCell>(&clear.body).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Phone(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, None, None).body).unwrap(),
        clear
    );
    let number = "  +61 (0)7 5550 0100 #*  ";
    let first = write(1, Some(number), Some("AU"));
    assert_eq!(first.status, 200);
    let first = serde_json::from_str::<TypedCell>(&first.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (
            3,
            CellValue::Phone(Some(PhoneValue::new(number.into(), Some("AU".into()))))
        )
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some(number), Some("AU")).body).unwrap(),
        first
    );
    let no_country = write(1, Some(number), None);
    assert_eq!(no_country.status, 200);
    assert_eq!(
        serde_json::from_str::<TypedCell>(&no_country.body)
            .unwrap()
            .revision,
        4
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "phone-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 5);
    assert!(
        history
            .iter()
            .any(|v| v.revision == 4 && v.before == "AU" && v.after.is_empty())
    );
    for (number, country, code, error) in [
        (
            "broken".to_owned(),
            None,
            "phone_format",
            EditError::PhoneFormat,
        ),
        ("1\n".into(), None, "phone_format", EditError::PhoneFormat),
        (
            "1".into(),
            Some("au".into()),
            "phone_country",
            EditError::PhoneCountry,
        ),
        (
            "1".into(),
            Some(String::new()),
            "phone_country",
            EditError::PhoneCountry,
        ),
        (
            "1".repeat(100_001),
            None,
            "text_limit",
            EditError::TextLimit,
        ),
        (
            "1".into(),
            Some("A".repeat(1001)),
            "link_format",
            EditError::LinkFormat,
        ),
    ] {
        let rejected = write(1, Some(&number), country.as_deref());
        assert_eq!(rejected.status, 422);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rejected.body).unwrap(),
            json!({"code":code})
        );
        assert_eq!(EditError::from_validation_body(&rejected.body), error);
    }
    assert_eq!(write(5, None, None).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":"1"}}).to_string()).status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &pair,
            &json!({"revision":1,"value":{"kind":"phone","value":null}}).to_string()
        )
        .status,
        403
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    let boundary_item = Uuid::from_u128(73);
    let boundary_value = CellValue::Phone(Some(PhoneValue::new("1".repeat(100_000), None)));
    let boundary = send(
        host.port,
        "PUT",
        &format!("{path}/{column}/{boundary_item}"),
        &authority,
        &headers,
        &serde_json::to_string(&CellEdit {
            revision: 1,
            value: boundary_value.clone(),
        })
        .unwrap(),
    );
    assert_eq!(boundary.status, 200);
    // Keep the raw helper's 64 KiB cap; the ordinary client reads this full pair.
    assert_eq!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .into_iter()
            .find(|v| v.column_id == column && v.item_id == boundary_item)
            .unwrap()
            .value,
        boundary_value
    );
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(1, Some(number), None).status, 403);
}

#[test]
fn browser_typed_country_preserves_exact_pairs_and_typed_rejections() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CountryValue, CreateColumn, EditError,
        TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("country-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"country-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &headers,
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for value in [
        json!({"kind":"country"}),
        json!({"kind":"country","value":"AU"}),
        json!({"kind":"country","value":{"code":"AU"}}),
        json!({"kind":"country","value":{"name":"Australia"}}),
        json!({"kind":"country","value":{"code":null,"name":"Australia"}}),
        json!({"kind":"country","value":{"code":"AU","name":null}}),
        json!({"kind":"country","value":{"code":"AU","name":"Australia","x":1}}),
        json!({"kind":"country","value":null,"text":"mixed"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    for body in [
        r#"{"revision":1,"value":{"kind":"country","value":{"code":"AU","code":"NZ","name":"Australia"}}}"#,
        r#"{"revision":1,"value":{"kind":"country","value":{"code":"AU","name":"Australia","name":"NZ"}}}"#,
        r#"{"revision":1,"value":{"kind":"country","value":null,"value":null}}"#,
    ] {
        assert_eq!(raw_write(body).status, 400);
    }
    let write = |revision, code: Option<&str>, name: Option<&str>| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Country(
                    code.zip(name)
                        .map(|(code, name)| CountryValue::new(code.into(), name.into())),
                ),
            })
            .unwrap(),
        )
    };
    let clear = write(1, None, None);
    assert_eq!(clear.status, 200);
    let clear = serde_json::from_str::<TypedCell>(&clear.body).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Country(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, None, None).body).unwrap(),
        clear
    );
    let first = write(1, Some("AU"), Some("Australia"));
    assert_eq!(first.status, 200);
    let first = serde_json::from_str::<TypedCell>(&first.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (
            3,
            CellValue::Country(Some(CountryValue::new("AU".into(), "Australia".into())))
        )
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some("AU"), Some("Australia")).body).unwrap(),
        first
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "country-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 4);
    for (code, name) in [
        ("au", "Australia"),
        ("A", "Australia"),
        ("AUS", "Australia"),
        ("A1", "Australia"),
        ("AU", ""),
        ("AU", "   "),
    ] {
        let rejected = write(1, Some(code), Some(name));
        assert_eq!(rejected.status, 422);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rejected.body).unwrap(),
            json!({"code":"country_format"})
        );
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::CountryFormat
        );
    }
    assert_eq!(write(1, Some("AU"), Some(&"x".repeat(161))).status, 422);
    assert_eq!(write(5, None, None).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":"AU"}}).to_string()).status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(1, Some("AU"), Some("Australia")).status, 403);
}

#[test]
fn browser_typed_week_preserves_monday_keys_and_rejects_other_days() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("week-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"week-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &headers,
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for value in [
        json!({"kind":"week"}),
        json!({"kind":"week","value":20261130}),
        json!({"kind":"week","value":null,"text":"mixed"}),
        json!({"kind":"date","value":"2026-11-30"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    let write = |revision, value: Option<&str>| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Week(value.map(str::to_owned)),
            })
            .unwrap(),
        )
    };
    let clear = write(1, None);
    assert_eq!(clear.status, 200);
    let clear = serde_json::from_str::<TypedCell>(&clear.body).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (2, CellValue::Week(None))
    );
    let first = write(1, Some("2026-11-30"));
    assert_eq!(first.status, 200);
    let first = serde_json::from_str::<TypedCell>(&first.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (3, CellValue::Week(Some("2026-11-30".into())))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some("2026-11-30")).body).unwrap(),
        first
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "week-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 3);
    for value in ["2026-12-01", "2026-11-29", "2026-12-06"] {
        let rejected = write(1, Some(value));
        assert_eq!(rejected.status, 422, "{value}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rejected.body).unwrap(),
            json!({"code":"week_start"})
        );
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::WeekStart
        );
    }
    for value in ["2026-02-30", "2026-11-30T00:00", ""] {
        let rejected = write(1, Some(value));
        assert_eq!(rejected.status, 422, "{value:?}");
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::InvalidDraft
        );
    }
    assert_eq!(write(5, None).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":"2026-11-30"}}).to_string())
            .status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(1, Some("2026-11-30")).status, 403);
}

#[test]
fn browser_typed_email_preserves_pair_shape_nullable_events_and_typed_rejections() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, EmailValue,
        TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("email-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"email-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &headers,
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for value in [
        json!({"kind":"email"}),
        json!({"kind":"email","value":"a@b"}),
        json!({"kind":"email","value":false}),
        json!({"kind":"email","value":{"address":"a@b"}}),
        json!({"kind":"email","value":{"address":null,"label":null}}),
        json!({"kind":"email","value":{"address":"a@b","label":1}}),
        json!({"kind":"email","value":{"address":"a@b","label":null,"url":"x"}}),
        json!({"kind":"email","value":null,"text":"x"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    for body in [
        r#"{"revision":1,"value":{"kind":"email","value":{"address":"a@b","address":"c@d","label":null}}}"#,
        r#"{"revision":1,"value":{"kind":"email","value":{"address":"a@b","label":null,"label":"x"}}}"#,
        r#"{"revision":1,"value":{"kind":"email","value":null,"value":null}}"#,
    ] {
        assert_eq!(raw_write(body).status, 400);
    }
    let write = |revision, address: Option<&str>, label: Option<&str>| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Email(
                    address.map(|v| EmailValue::new(v.into(), label.map(str::to_owned))),
                ),
            })
            .unwrap(),
        )
    };
    let address = "Review+Tag@Example.INVALID";
    let first = write(1, Some(address), None);
    assert_eq!(first.status, 200);
    let first = serde_json::from_str::<TypedCell>(&first.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (first.revision, first.value.clone()),
        (
            2,
            CellValue::Email(Some(EmailValue::new(address.into(), None)))
        )
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some(address), None).body).unwrap(),
        first
    );
    let empty = write(1, Some(address), Some(""));
    assert_eq!(empty.status, 200);
    let empty = serde_json::from_str::<TypedCell>(&empty.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (empty.revision, empty.value.clone()),
        (
            3,
            CellValue::Email(Some(EmailValue::new(address.into(), Some(String::new()))))
        )
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "email-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 4);
    assert!(
        history
            .iter()
            .any(|v| v.revision == 3 && v.before.is_empty() && v.after.is_empty())
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some(address), Some("")).body).unwrap(),
        empty
    );
    for (address, label, code, error) in [
        (
            "broken".to_owned(),
            None,
            "email_format",
            EditError::EmailFormat,
        ),
        (" a@b".into(), None, "email_format", EditError::EmailFormat),
        (
            "e\u{0301}@h".into(),
            None,
            "email_format",
            EditError::EmailFormat,
        ),
        (
            format!("{}@b", "a".repeat(99_999)),
            None,
            "text_limit",
            EditError::TextLimit,
        ),
        (
            "a@b".into(),
            Some("x".repeat(1001)),
            "link_format",
            EditError::LinkFormat,
        ),
    ] {
        let rejected = write(1, Some(&address), label.as_deref());
        assert_eq!(rejected.status, 422);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rejected.body).unwrap(),
            json!({"code":code})
        );
        assert_eq!(EditError::from_validation_body(&rejected.body), error);
    }
    assert_eq!(write(4, None, None).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":"a@b"}}).to_string()).status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &pair,
            &json!({"revision":1,"value":{"kind":"email","value":null}}).to_string()
        )
        .status,
        403
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), history);
    let clear = write(1, None, None);
    assert_eq!(clear.status, 200);
    let clear = serde_json::from_str::<TypedCell>(&clear.body).unwrap();
    assert_eq!(
        (clear.revision, clear.value.clone()),
        (4, CellValue::Email(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, None, None).body).unwrap(),
        clear
    );
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    let boundary_value = CellValue::Email(Some(EmailValue::new(
        format!("{}@b", "a".repeat(99_998)),
        Some("😀".repeat(500)),
    )));
    let boundary_item = Uuid::from_u128(73);
    let boundary = send(
        host.port,
        "PUT",
        &format!("{path}/{column}/{boundary_item}"),
        &authority,
        &headers,
        &serde_json::to_string(&CellEdit {
            revision: 1,
            value: boundary_value.clone(),
        })
        .unwrap(),
    );
    assert_eq!(boundary.status, 200);
    // The raw duplicate-field helper intentionally caps responses at 64 KiB.
    // Verify the large accepted payload through the ordinary native reader.
    assert_eq!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .into_iter()
            .find(|cell| cell.column_id == column && cell.item_id == boundary_item)
            .unwrap()
            .value,
        boundary_value
    );
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(1, Some(address), None).status, 403);
}

#[test]
fn browser_typed_link_requires_complete_pairs_and_preserves_nullable_labels() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, LinkValue, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("link-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"link-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &headers,
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for value in [
        json!({"kind":"link"}),
        json!({"kind":"link","value":"https://example.invalid"}),
        json!({"kind":"link","value":false}),
        json!({"kind":"link","value":1}),
        json!({"kind":"link","value":{"url":"x"}}),
        json!({"kind":"link","value":{"label":null}}),
        json!({"kind":"link","value":{"url":null,"label":null}}),
        json!({"kind":"link","value":{"url":"x","label":1}}),
        json!({"kind":"link","value":{"url":"x","label":null,"date":"2026-11-30"}}),
        json!({"kind":"link","value":null,"label":"mixed"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    for body in [
        r#"{"revision":1,"value":{"kind":"link","value":{"url":"x","url":"y","label":null}}}"#,
        r#"{"revision":1,"value":{"kind":"link","value":{"url":"x","label":null,"label":"y"}}}"#,
        r#"{"revision":1,"value":{"kind":"link","value":null,"value":{"url":"x","label":null}}}"#,
    ] {
        assert_eq!(raw_write(body).status, 400);
    }
    let write = |revision, url: Option<&str>, label: Option<&str>| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::Link(
                    url.map(|url| LinkValue::new(url.into(), label.map(str::to_owned))),
                ),
            })
            .unwrap(),
        )
    };
    let selected = write(1, Some("javascript:alert(1)"), Some(""));
    assert_eq!(selected.status, 200);
    let selected = serde_json::from_str::<TypedCell>(&selected.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (selected.revision, selected.value.clone()),
        (
            2,
            CellValue::Link(Some(LinkValue::new(
                "javascript:alert(1)".into(),
                Some(String::new())
            )))
        )
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some("javascript:alert(1)"), None).body)
            .unwrap(),
        selected
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "link-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 4);
    assert_eq!(
        history
            .iter()
            .filter(|v| v.before.is_empty() && v.after.is_empty())
            .count(),
        1
    );
    let url = " https://Example.invalid/Exact?A=1&b=2\t ";
    let changed = write(1, Some(url), None);
    assert_eq!(changed.status, 200);
    let changed = serde_json::from_str::<TypedCell>(&changed.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (changed.revision, changed.value.clone()),
        (3, CellValue::Link(Some(LinkValue::new(url.into(), None))))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, Some(url), Some("")).body).unwrap(),
        changed
    );
    assert!(read().cells.contains(&changed));
    assert_eq!(native.item_activity(SELECTED, item).unwrap().len(), 6);
    for (url, label) in [
        (" \t\u{0085}".to_owned(), None),
        ("x".repeat(8193), None),
        ("x".into(), Some("x".repeat(1001))),
    ] {
        let rejected = write(1, Some(&url), label.as_deref());
        assert_eq!(rejected.status, 422);
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::LinkFormat
        );
    }
    assert_eq!(write(4, None, None).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"date","value":null}}).to_string()).status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &pair,
            &json!({"revision":1,"value":{"kind":"link","value":null}}).to_string()
        )
        .status,
        403
    );
    let cleared = write(1, None, None);
    assert_eq!(cleared.status, 200);
    let cleared = serde_json::from_str::<TypedCell>(&cleared.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (4, CellValue::Link(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(1, None, None).body).unwrap(),
        cleared
    );
    let boundary_url = "x".repeat(8192);
    let boundary_label = "r".repeat(1000);
    let boundary = send(
        host.port,
        "PUT",
        &format!("{path}/{column}/{}", Uuid::from_u128(73)),
        &authority,
        &headers,
        &serde_json::to_string(&CellEdit {
            revision: 1,
            value: CellValue::Link(Some(LinkValue::new(boundary_url, Some(boundary_label)))),
        })
        .unwrap(),
    );
    assert_eq!(boundary.status, 200);
    assert!(
        serde_json::from_str::<TypedCell>(&boundary.body)
            .unwrap()
            .checked()
            .is_ok()
    );
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(1, Some("https://example.invalid"), None).status, 403);
}

#[test]
fn browser_typed_color_picker_requires_exact_frames_and_preserves_case_changes() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, EditError, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("color-owner", &password, Role::Owner);
    let catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"color-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let read = || {
        let response = send(host.port, "GET", &path, &authority, &pair, "");
        assert_eq!(response.status, 200);
        serde_json::from_str::<ColumnTable>(&response.body)
            .unwrap()
            .checked()
            .unwrap()
    };
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: read().board_revision,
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
        send(
            host.port,
            "POST",
            &path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            &serde_json::to_string(&input).unwrap()
        )
        .status,
        200
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let raw_write = |body: &str| {
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &[pair[0], pair[1], ("Origin", &origin)],
            body,
        )
    };
    for value in [
        json!({"kind":"color_picker"}),
        json!({"kind":"color_picker","value":false}),
        json!({"kind":"color_picker","value":0}),
        json!({"kind":"color_picker","value":{"hex":"#123456"}}),
        json!({"kind":"color_picker","value":"#123456","text":"mixed"}),
    ] {
        assert_eq!(
            raw_write(&json!({"revision":1,"value":value}).to_string()).status,
            400
        );
    }
    assert_eq!(
        raw_write(
            r##"{"revision":1,"value":{"kind":"color_picker","value":"#123456","value":null}}"##
        )
        .status,
        400
    );
    let write = |value: Option<&str>, revision| {
        raw_write(
            &serde_json::to_string(&CellEdit {
                revision,
                value: CellValue::ColorPicker(value.map(str::to_owned)),
            })
            .unwrap(),
        )
    };
    let selected = write(Some("#AbCdEf"), 1);
    assert_eq!(selected.status, 200);
    let selected = serde_json::from_str::<TypedCell>(&selected.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (selected.revision, selected.value.color_hex()),
        (2, Some("#AbCdEf"))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(Some("#AbCdEf"), 1).body).unwrap(),
        selected
    );
    let lower = write(Some("#abcdef"), 1);
    assert_eq!(lower.status, 200);
    let lower = serde_json::from_str::<TypedCell>(&lower.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(
        (lower.revision, lower.value.color_hex()),
        (3, Some("#abcdef"))
    );
    assert!(read().cells.contains(&lower));
    for value in ["", "#abc", "#00000000", "red", " #abcdef", "#１２３４５６"] {
        let rejected = write(Some(value), 1);
        assert_eq!(rejected.status, 422);
        assert_eq!(
            EditError::from_validation_body(&rejected.body),
            EditError::InvalidDraft
        );
    }
    assert_eq!(write(None, 4).status, 409);
    assert_eq!(
        raw_write(&json!({"revision":1,"value":{"kind":"text","value":"#123456"}}).to_string())
            .status,
        422
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    assert_eq!(
        send(
            host.port,
            "PUT",
            &cell_path,
            &authority,
            &pair,
            &json!({"revision":1,"value":{"kind":"color_picker","value":null}}).to_string()
        )
        .status,
        403
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "color-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 4);
    assert!(
        history.iter().any(|entry| entry.before == "#AbCdEf"
            && entry.after == "#abcdef"
            && entry.revision == 3)
    );
    let cleared = write(None, 1);
    assert_eq!(cleared.status, 200);
    let cleared: TypedCell = serde_json::from_str(&cleared.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (4, CellValue::ColorPicker(None))
    );
    assert_eq!(
        serde_json::from_str::<TypedCell>(&write(None, 1).body).unwrap(),
        cleared
    );
    assert_eq!(read(), native.read_columns(SELECTED).unwrap());
    catalog.membership(&f, false);
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair, "").status,
        403
    );
    assert_eq!(write(Some("#123456"), 1).status, 403);
}

#[test]
fn browser_typed_checkbox_columns_reject_coercion_and_share_nullable_boolean_values() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, NameEdit, TypedCell,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("checkbox-owner", &password, Role::Owner);
    let _catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"checkbox-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let response = send(host.port, "GET", &path, &authority, &pair, "");
    assert_eq!(response.status, 200);
    let initial: ColumnTable = serde_json::from_str(&response.body).unwrap();
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Checkbox".into(),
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
    let response = send(
        host.port,
        "POST",
        &path,
        &authority,
        &headers,
        &serde_json::to_string(&input).unwrap(),
    );
    assert_eq!(response.status, 200);
    let created = serde_json::from_str::<ColumnTable>(&response.body)
        .unwrap()
        .checked()
        .unwrap();
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column && definition.kind == ColumnKind::Checkbox)
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for body in [
        r#"{"revision":1,"value":{"kind":"checkbox"}}"#,
        r#"{"revision":1,"value":{"kind":"checkbox","value":"false"}}"#,
        r#"{"revision":1,"value":{"kind":"checkbox","value":0}}"#,
        r#"{"revision":1,"value":{"kind":"checkbox","value":1}}"#,
        r#"{"revision":1,"value":{"kind":"checkbox","value":false,"text":"mixed"}}"#,
    ] {
        assert_eq!(write(body).status, 400);
    }
    let edit = CellEdit {
        revision: 1,
        value: CellValue::Checkbox(Some(true)),
    };
    let body = serde_json::to_string(&edit).unwrap();
    assert_eq!(
        send(host.port, "PUT", &cell_path, &authority, &pair, &body).status,
        403
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    let response = write(&body);
    assert_eq!(response.status, 200);
    let checked: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!(
        (checked.revision, checked.value.clone()),
        (2, CellValue::Checkbox(Some(true)))
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "checkbox-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&checked)
    );
    native
        .rename_main_table_item(
            SELECTED,
            item,
            &NameEdit {
                title: "Ink checked".into(),
                revision: 2,
            },
        )
        .unwrap();
    let response = write(r#"{"revision":1,"value":{"kind":"checkbox","value":false}}"#);
    assert_eq!(response.status, 200);
    let unchecked: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!(
        (unchecked.revision, unchecked.value.clone()),
        (4, CellValue::Checkbox(Some(false)))
    );
    assert_eq!(
        native
            .save_cell(
                SELECTED,
                column,
                item,
                &CellEdit {
                    revision: 1,
                    value: CellValue::Checkbox(Some(false))
                }
            )
            .unwrap(),
        unchecked
    );
    assert_eq!(
        write(r#"{"revision":5,"value":{"kind":"checkbox","value":null}}"#).status,
        409
    );
    let wrong_kind = write(r#"{"revision":1,"value":{"kind":"text","value":"false"}}"#);
    assert_eq!(wrong_kind.status, 422);
    assert!(wrong_kind.body.is_empty());
    let response = write(r#"{"revision":1,"value":{"kind":"checkbox","value":null}}"#);
    assert_eq!(response.status, 200);
    let cleared: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (5, CellValue::Checkbox(None))
    );
    assert_eq!(
        native
            .save_cell(
                SELECTED,
                column,
                item,
                &CellEdit {
                    revision: 1,
                    value: CellValue::Checkbox(None)
                }
            )
            .unwrap(),
        cleared
    );
    let read = send(host.port, "GET", &path, &authority, &pair, "");
    assert_eq!(read.status, 200);
    assert_eq!(
        serde_json::from_str::<ColumnTable>(&read.body).unwrap(),
        native.read_columns(SELECTED).unwrap()
    );
    let history = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(history.len(), 6);
    assert_eq!(
        history
            .iter()
            .filter(|entry| entry.field == "Checkbox" && entry.after == "[]")
            .count(),
        2
    );
    assert!(history.iter().any(|entry| entry.field == "Checkbox"
        && entry.before.is_empty()
        && entry.after == "True"));
    assert!(history.iter().any(|entry| entry.field == "Checkbox"
        && entry.before == "True"
        && entry.after == "False"));
    assert!(history.iter().any(|entry| entry.field == "Checkbox"
        && entry.before == "False"
        && entry.after.is_empty()));
}

#[test]
fn browser_typed_date_columns_require_complete_civil_pairs_and_bound_writes() {
    use boardcraft_mobile_edit_client::{
        CellEdit, CellValue, ColumnKind, ColumnTable, CreateColumn, DateValue, EditError,
        TypedCell, UserDateFormat, UserPresentation, UserTimeFormat, UserWeekStart,
    };
    use selection::SELECTED;
    use serde_json::json;
    use uuid::Uuid;
    let f = Fixture::start();
    let password = Uuid::new_v4().to_string();
    let owner = f.seed_account("date-owner", &password, Role::Owner);
    let _catalog = selection::Catalog::new(&f, owner);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"date-owner","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [("Cookie", cookie), ("Boardcraft-Web", binding.as_str())];
    let headers = [pair[0], pair[1], ("Origin", origin.as_str())];
    let path = format!("/web/api/navigation/columns/{SELECTED}");
    let initial: ColumnTable =
        serde_json::from_str(&send(host.port, "GET", &path, &authority, &pair, "").body).unwrap();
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
            .query_one("SELECT count(*) FROM personal_users WHERE id=$1", &[&owner])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    f.connect().execute("INSERT INTO personal_users(id,revision,date_format,time_format) VALUES($1,5,'month_first','twelve_hour')",&[&owner]).unwrap();
    let presentation =
        UserPresentation::new(5, UserDateFormat::MonthFirst, UserTimeFormat::TwelveHour)
            .with_calendar_today(today.clone())
            .with_calendar_week_start(UserWeekStart::Monday);
    let peer_password = Uuid::new_v4().to_string();
    let peer = f.seed_account("date-peer", &peer_password, Role::Member);
    f.connect()
        .execute(
            "INSERT INTO board_subscribers(board_id,account_id) VALUES($1,$2)",
            &[&SELECTED, &peer],
        )
        .unwrap();
    f.connect().execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1",&[&SELECTED,&peer]).unwrap();
    let peer_login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"date-peer","password":peer_password}).to_string(),
    );
    assert_eq!(peer_login.status, 200);
    let peer_binding: String = serde_json::from_str(&peer_login.body).unwrap();
    let peer_cookie = peer_login
        .cookie
        .as_deref()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let peer_pair = [
        ("Cookie", peer_cookie),
        ("Boardcraft-Web", peer_binding.as_str()),
    ];
    let peer_response = send(host.port, "GET", &path, &authority, &peer_pair, "");
    assert_eq!(peer_response.status, 200);
    let peer_read: ColumnTable = serde_json::from_str(&peer_response.body).unwrap();
    assert_eq!(peer_read.actor_id, peer);
    assert_eq!(
        peer_read.user_presentation,
        UserPresentation::default()
            .with_calendar_today(today.clone())
            .with_calendar_week_start(UserWeekStart::Monday)
    );
    assert_eq!(peer_read.cells, initial.cells);
    assert_eq!(
        f.connect()
            .query_one("SELECT count(*) FROM personal_users WHERE id=$1", &[&peer])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    f.connect().execute("INSERT INTO personal_users(id,revision,date_format,time_format) VALUES($1,6,'day_first','twenty_four_hour')",&[&peer]).unwrap();
    let peer_read: ColumnTable =
        serde_json::from_str(&send(host.port, "GET", &path, &authority, &peer_pair, "").body)
            .unwrap();
    assert_eq!(
        peer_read.user_presentation,
        UserPresentation::new(6, UserDateFormat::DayFirst, UserTimeFormat::TwentyFourHour)
            .with_calendar_today(today.clone())
            .with_calendar_week_start(UserWeekStart::Monday)
    );
    let own_read: ColumnTable =
        serde_json::from_str(&send(host.port, "GET", &path, &authority, &pair, "").body).unwrap();
    assert_eq!(own_read.actor_id, owner);
    assert_eq!(own_read.user_presentation, presentation);
    let column = Uuid::new_v4();
    let input = CreateColumn {
        preserve_text_on_connect: false,
        connection_config: None,
        id: column,
        board_revision: initial.board_revision,
        column_revision: 0,
        title: "Date".into(),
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
    let response = send(
        host.port,
        "POST",
        &path,
        &authority,
        &headers,
        &serde_json::to_string(&input).unwrap(),
    );
    assert_eq!(response.status, 200);
    let created = serde_json::from_str::<ColumnTable>(&response.body)
        .unwrap()
        .checked()
        .unwrap();
    assert_eq!(created.user_presentation, presentation);
    assert!(
        created
            .columns
            .iter()
            .any(|definition| definition.id == column && definition.kind == ColumnKind::Date)
    );
    let item = Uuid::from_u128(61);
    let cell_path = format!("{path}/{column}/{item}");
    let write = |body: &str| send(host.port, "PUT", &cell_path, &authority, &headers, body);
    for body in [
        r#"{"revision":1,"value":{"kind":"date"}}"#,
        r#"{"revision":1,"value":{"kind":"date","value":"2024-02-29"}}"#,
        r#"{"revision":1,"value":{"kind":"date","value":{"date":"2024-02-29"}}}"#,
        r#"{"revision":1,"value":{"kind":"date","value":{"date":null,"time":null}}}"#,
        r#"{"revision":1,"value":{"kind":"date","value":{"date":"2024-02-29","time":null,"checked":false}}}"#,
        r#"{"revision":1,"value":{"kind":"date","value":{"date":"2024-02-29","time":null,"time":"00:00:00"}}}"#,
    ] {
        assert_eq!(write(body).status, 400);
    }
    let edit = CellEdit {
        revision: 1,
        value: CellValue::Date(Some(DateValue::new(
            "2024-02-29".into(),
            Some("00:00:00".into()),
        ))),
    };
    let body = serde_json::to_string(&edit).unwrap();
    assert_eq!(
        send(host.port, "PUT", &cell_path, &authority, &pair, &body).status,
        403
    );
    assert_eq!(
        send(host.port, "GET", &path, &authority, &pair[..1], "").status,
        401
    );
    let response = write(&body);
    assert_eq!(response.status, 200);
    let saved: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!(
        (saved.revision, saved.value.clone()),
        (2, edit.value.clone())
    );
    let token = boardcraft_account::sign_in(&f.schema.config, "date-owner", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert!(
        native
            .read_columns(SELECTED)
            .unwrap()
            .cells
            .contains(&saved)
    );
    assert_eq!(
        native.save_cell(SELECTED, column, item, &edit).unwrap(),
        saved
    );
    let entries = native.item_activity(SELECTED, item).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries.iter().filter(|entry| entry.after == "[]").count(),
        2
    );
    for (date, time, code, expected) in [
        ("1992-03-01", "02:30:00", "date_clock", EditError::DateClock),
        ("0001-01-01", "00:00:00", "date_range", EditError::DateRange),
    ] {
        let response = write(
            &json!({"revision":1,"value":{"kind":"date","value":{"date":date,"time":time}}})
                .to_string(),
        );
        assert_eq!(response.status, 422);
        assert!(response.body.len() <= 128);
        assert_eq!(response.body, json!({"code":code}).to_string());
        assert_eq!(EditError::from_validation_body(&response.body), expected);
    }
    for body in [
        r#"{"revision":1,"value":{"kind":"date","value":{"date":"2023-02-29","time":null}}}"#,
        r#"{"revision":1,"value":{"kind":"date","value":{"date":"2024-02-29","time":"12:30"}}}"#,
        r#"{"revision":1,"value":{"kind":"text","value":"2024-02-29"}}"#,
    ] {
        let response = write(body);
        assert_eq!(response.status, 422);
        assert!(response.body.is_empty());
    }
    assert_eq!(
        write(r#"{"revision":3,"value":{"kind":"date","value":null}}"#).status,
        409
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap(), entries);
    let response = write(r#"{"revision":1,"value":{"kind":"date","value":null}}"#);
    assert_eq!(response.status, 200);
    let cleared: TypedCell = serde_json::from_str(&response.body).unwrap();
    assert_eq!(
        (cleared.revision, cleared.value.clone()),
        (3, CellValue::Date(None))
    );
    assert_eq!(
        native
            .save_cell(
                SELECTED,
                column,
                item,
                &CellEdit {
                    revision: 1,
                    value: CellValue::Date(None)
                }
            )
            .unwrap(),
        cleared
    );
    let read = send(host.port, "GET", &path, &authority, &pair, "");
    assert_eq!(
        serde_json::from_str::<ColumnTable>(&read.body).unwrap(),
        native.read_columns(SELECTED).unwrap()
    );
    assert_eq!(native.item_activity(SELECTED, item).unwrap().len(), 6);
}

#[test]
fn historical_quick_filters_keep_their_predicates_and_personal_privacy() {
    use selection::SELECTED;
    use serde_json::json;
    let f = Fixture::start();
    let password = uuid::Uuid::new_v4().to_string();
    let member = f.seed_account("reader", &password, Role::Member);
    let catalog = selection::Catalog::new(&f, member);
    let host = Host::start_web_api(&f.schema.config, BoardId::new(f.board).unwrap()).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let login = send(
        host.port,
        "POST",
        "/web/api/session",
        &authority,
        &[("Origin", &origin), ("Boardcraft-Web", "login")],
        &json!({"identifier":"reader","password":password}).to_string(),
    );
    assert_eq!(login.status, 200);
    let binding: String = serde_json::from_str(&login.body).unwrap();
    let cookie = login.cookie.as_deref().unwrap().split(';').next().unwrap();
    let pair = [
        ("Cookie", cookie),
        ("Boardcraft-Web", binding.as_str()),
        ("Origin", origin.as_str()),
    ];
    let id = uuid::Uuid::new_v4();
    let mut db = f.connect();
    // Historical records are arranged directly; the retired private-creation API is not product behavior.
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared,status_values,group_ids) VALUES($1,$2,'Scope','Ink',$3,false,ARRAY['stuck'],ARRAY['main'])",&[&id,&SELECTED,&member]).unwrap();
    let token = boardcraft_account::sign_in(&f.schema.config, "reader", &password).unwrap();
    let native = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    let visible = native.read_view_catalog(SELECTED).unwrap();
    let saved = visible.views.iter().find(|view| view.id == id).unwrap();
    assert_eq!(saved.filter, "Ink");
    assert_eq!(saved.filters.status_values, ["stuck"]);
    assert!(!saved.shared && saved.settings.is_none());
    assert!(!saved.issues.is_empty());
    let second_password = uuid::Uuid::new_v4().to_string();
    let second = f.seed_account("second", &second_password, Role::Member);
    db.execute("INSERT INTO workspace_members(workspace_id,account_id) SELECT workspace_id,$2 FROM board_policies WHERE board_id=$1",&[&SELECTED,&second]).unwrap();
    db.execute(
        "INSERT INTO board_subscribers VALUES($1,$2)",
        &[&SELECTED, &second],
    )
    .unwrap();
    let token = boardcraft_account::sign_in(&f.schema.config, "second", &second_password).unwrap();
    let other = EditClient::with_bearer(host.port, token.encoded()).unwrap();
    assert!(
        !other
            .read_view_catalog(SELECTED)
            .unwrap()
            .views
            .iter()
            .any(|view| view.id == id)
    );
    let own = uuid::Uuid::new_v4();
    db.execute("INSERT INTO saved_views(id,board_id,name,filter,created_by,shared) VALUES($1,$2,'Scope','Sketch',$3,false)",&[&own,&SELECTED,&second]).unwrap();
    assert!(
        other
            .read_view_catalog(SELECTED)
            .unwrap()
            .views
            .iter()
            .any(|view| view.id == own)
    );
    assert!(
        !native
            .read_view_catalog(SELECTED)
            .unwrap()
            .views
            .iter()
            .any(|view| view.id == own)
    );
    db.execute("UPDATE saved_views SET shared=true WHERE id=$1", &[&own])
        .unwrap();
    let accepted = native.read_view_catalog(SELECTED).unwrap();
    assert!(
        accepted
            .views
            .iter()
            .any(|view| view.id == own && view.shared)
    );
    boardcraft_board::store::migrate(&mut db).unwrap();
    assert_eq!(native.read_view_catalog(SELECTED).unwrap(), accepted);
    db.execute("UPDATE accounts SET role='viewer' WHERE id=$1", &[&member])
        .unwrap();
    assert_eq!(native.read_view_catalog(SELECTED).unwrap(), accepted);
    assert_eq!(
        send(
            host.port,
            "POST",
            &format!("/web/api/navigation/boards/{SELECTED}/views"),
            &authority,
            &pair,
            &json!({"id":id,"name":"Retired","filter":""}).to_string()
        )
        .status,
        404
    );
    db.execute("UPDATE accounts SET role='member' WHERE id=$1", &[&member])
        .unwrap();
    catalog.membership(&f, false);
    assert!(matches!(
        native.read_view_catalog(SELECTED),
        Err(boardcraft_mobile_edit_client::EditError::PermissionDenied)
    ));
}

pub(super) fn check() {
    let f = Fixture::start();
    let board = BoardId::new(f.board).unwrap();
    let password = uuid::Uuid::new_v4().to_string();
    let member = f.seed_account("reader", &password, Role::Member);
    let catalog = selection::Catalog::new(&f, member);
    let host = Host::start_web_api(&f.schema.config, board).unwrap();
    let nav = Host::start_with_navigation(&f.schema.config, board).unwrap();
    let authority = format!("127.0.0.1:{}", host.port);
    let origin = format!("http://{authority}");
    let foreign = format!("http://127.0.0.1:{}", nav.port);
    let login = serde_json::json!({"identifier":"reader","password":password}).to_string();
    let api = "/web/api/session";
    let binding = "Boardcraft-Web";
    let exact = ("Origin", origin.as_str());
    let start = (binding, "login");
    let local = |method, path, fields: &[(&str, &str)], body| {
        send(host.port, method, path, &authority, fields, body)
    };
    fn denied(reply: Reply) {
        assert!(
            (400..500).contains(&reply.status) && reply.cookie.is_none() && reply.body.is_empty()
        );
    }
    for fields in [
        vec![start],
        vec![exact],
        vec![start, ("Origin", "null")],
        vec![start, ("Origin", foreign.as_str())],
        vec![start, exact, exact],
        vec![start, exact, ("Authorization", "Bearer invalid")],
    ] {
        denied(local("POST", api, &fields, &login));
    }
    denied(send(
        host.port,
        "POST",
        api,
        "localhost",
        &[start, exact],
        &login,
    ));
    denied(local("POST", "/session", &[exact], &login));
    assert_no_session(&f);
    let reply = local("POST", api, &[exact, start], &login);
    assert_eq!(reply.status, 200);
    let issued = reply.cookie.unwrap();
    let mut parts = issued.split(';').map(str::trim);
    let cookie = parts.next().unwrap();
    let flags = parts.collect::<Vec<_>>();
    assert!(
        flags.len() == 4
            && flags.contains(&"Max-Age=34560000")
            && flags.contains(&"HttpOnly")
            && flags.contains(&"SameSite=Strict")
            && flags.contains(&"Path=/web/api")
    );
    let key: String = serde_json::from_str(&reply.body).unwrap();
    let handle = cookie.split_once('=').unwrap().1;
    assert!(
        handle != key
            && [key.as_str(), handle]
                .iter()
                .all(|v| Token::from_encoded(v).is_err())
    );
    let pair = [("Cookie", cookie), (binding, key.as_str())];
    let first = StoredSession::only(&f, member);
    for fields in [&pair[..1], &pair[1..]] {
        denied(local("GET", api, fields, ""));
    }
    denied(local("GET", api, &[pair[0], pair[1], pair[1]], ""));
    denied(local(
        "GET",
        api,
        &[pair[0], pair[1], ("Origin", &foreign)],
        "",
    ));
    denied(local("GET", "/session", &pair, ""));
    for port in [f.host.port, nav.port] {
        denied(send(
            port,
            "GET",
            api,
            &format!("127.0.0.1:{port}"),
            &pair,
            "",
        ));
    }
    assert_eq!(local("GET", api, &pair, "").status, 200);
    // Cookies share the loopback host, not its port. Even both halves from this
    // origin must not select a session in a different origin.
    let peer = Host::start_web_api(&f.schema.config, board).unwrap();
    denied(send(
        peer.port,
        "GET",
        api,
        &format!("127.0.0.1:{}", peer.port),
        &pair,
        "",
    ));
    assert_eq!(local("GET", api, &pair, "").status, 200);
    let selected = format!("/web/api/navigation/boards/{}", selection::SELECTED);
    assert_eq!(local("GET", &selected, &pair, "").status, 200);
    let edit = format!("{selected}/items/{}/name", uuid::Uuid::from_u128(61));
    for (method, path, body) in [
        ("PUT", edit.as_str(), r#"{"title":"Coral","revision":1}"#),
        ("POST", "/web/api/session/logout", ""),
    ] {
        for extra in [
            vec![],
            vec![("Origin", "null")],
            vec![("Origin", foreign.as_str())],
            vec![exact, exact],
            vec![exact, ("Authorization", "Bearer invalid")],
        ] {
            let mut fields = pair.to_vec();
            fields.extend(extra);
            denied(local(method, path, &fields, body));
        }
        denied(send(
            host.port,
            method,
            path,
            "localhost",
            &[pair[0], pair[1], exact],
            body,
        ));
    }
    assert!(first == StoredSession::only(&f, member));
    catalog.check(&f, true);
    let native = boardcraft_account::sign_in(&f.schema.config, "reader", &password).unwrap();
    let client = EditClient::with_bearer(host.port, native.encoded()).unwrap();
    client.resolve().unwrap();
    let mixed = ("Authorization", format!("Bearer {}", native.encoded()));
    denied(local(
        "GET",
        api,
        &[pair[0], pair[1], (mixed.0, &mixed.1)],
        "",
    ));
    denied(local(
        "GET",
        "/session",
        &[pair[0], pair[1], (mixed.0, &mixed.1)],
        "",
    ));
    assert_eq!(
        local(
            "POST",
            "/web/api/session/logout",
            &[pair[0], pair[1], exact],
            ""
        )
        .status,
        200
    );
    denied(local("GET", api, &pair, ""));
    client.resolve().unwrap();
    assert!(first != StoredSession::only(&f, member));
    catalog.check(&f, true);
}
