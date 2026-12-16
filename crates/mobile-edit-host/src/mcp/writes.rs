//! Translate Tuesday write contracts to authenticated native mutations.
use crate::{
    access::{self, Actor, Operation},
    column_cells,
    realtime::Hub,
};
use boardcraft_account::Account;
use boardcraft_board::{BoardId, ItemId, automation, history, store};
use boardcraft_mobile_edit_client::{
    CellEdit, CellValue as C, ChangeKind, CountryValue, DateValue, DropdownValue, EmailValue,
    LinkValue, LocationValue, PeopleValue, PhoneValue, TagsValue, TimelineValue, VoteValue,
};
use postgres::{Client, Transaction};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

const INVALID: &str = "VALIDATION: Supply the documented input fields, IDs and revisions.";
const ACCESS: &str = "ACCESS: This operation is unavailable for the current account.";
const CONFLICT: &str = "CONFLICT: The item or board changed. Read it again before retrying.";
const FAILED: &str = "Could not complete the operation.";
type Result<T> = std::result::Result<T, String>;
fn failed<T>(_: T) -> String {
    FAILED.into()
}
fn status(code: u16) -> String {
    match code {
        401 | 403 | 404 => ACCESS,
        409 => CONFLICT,
        400 | 422 => INVALID,
        _ => FAILED,
    }
    .into()
}
fn id(input: &Value, key: &str) -> Result<Uuid> {
    input[key]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .filter(|v| !v.is_nil())
        .ok_or_else(|| INVALID.into())
}
fn revision(v: &Value) -> Result<i64> {
    v.as_i64()
        .filter(|r| (0..=i32::MAX as i64).contains(r))
        .ok_or_else(|| INVALID.into())
}
fn decode<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|_| INVALID.into())
}
fn authorize(
    tx: &mut Transaction<'_>,
    actor: &Actor,
    board: Uuid,
    op: Operation,
) -> Result<(BoardId, Account)> {
    let board = BoardId::new(board).ok_or(INVALID)?;
    let account = actor.resolve(tx).map_err(status)?;
    access::authorize(tx, &account, board, op).map_err(status)?;
    Ok((board, account))
}
pub(super) fn request(
    db: &mut Client,
    name: &str,
    args: &Value,
    actor: &Actor,
    hub: &Hub,
) -> Result<Value> {
    let input = match &args["input"] {
        Value::String(raw) => serde_json::from_str(raw).map_err(|_| INVALID)?,
        v if v.is_object() => v.clone(),
        _ => return Err(INVALID.into()),
    };
    match name {
        "save_item" => item(db, actor, hub, decode(&input)?),
        "save_post" => post(db, actor, decode(&input)?),
        "save_cell" => cell(db, actor, &input),
        "change_items" => batch(db, actor, hub, decode(&input)?),
        _ => Err(INVALID.into()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PostInput {
    id: Uuid,
    item_id: Uuid,
    parent_id: Option<Uuid>,
    expected_revision: i32,
    html: String,
    format: Option<String>,
}
fn post(db: &mut Client, actor: &Actor, input: PostInput) -> Result<Value> {
    if input.id.is_nil()
        || input.item_id.is_nil()
        || input.expected_revision < 1
        || !matches!(input.format.as_deref(), None | Some("html" | "markdown"))
    {
        return Err(INVALID.into());
    }
    let board = super::reads::item_board(db, actor, &json!(input.item_id), &Value::Null)?;
    let draft = json!({"id":input.id,"parent_id":input.parent_id,"item_revision":input.expected_revision,
        "body":input.html,"body_format":input.format.as_deref().unwrap_or("html")});
    Ok(
        json!({"query":"mutation($boardId:UUID!,$itemId:UUID!,$input:String!){saveItemPost(boardId:$boardId,itemId:$itemId,input:$input){boardId itemId itemRevision posts{id parentId authorId body html bodyFormat mentionIds createdAt edited pinned replyCount}}}",
        "variables":{"boardId":board,"itemId":input.item_id,"input":draft.to_string()}}),
    )
}

fn cell(db: &mut Client, actor: &Actor, input: &Value) -> Result<Value> {
    let board = id(input, "boardId")?;
    let item = id(input, "itemId")?;
    let column = id(input, "columnId")?;
    let rev = revision(&input["expectedRevision"])?;
    if rev == 0 {
        return Err(INVALID.into());
    }
    let mut tx = db.transaction().map_err(failed)?;
    authorize(&mut tx, actor, board, Operation::SelectedWrite)?;
    let row = tx
        .query_opt(
            "SELECT kind,legacy_field FROM board_columns WHERE board_id=$1 AND id=$2 AND state=0",
            &[&board, &column],
        )
        .map_err(failed)?
        .ok_or(INVALID)?;
    let kind: &str = row.get(0);
    let legacy: Option<&str> = row.get(1);
    if matches!(legacy, Some("recorded" | "enteredBy")) {
        return Err(INVALID.into());
    }
    let voters = if kind == "vote" {
        tx.query_opt(
            "SELECT people FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
            &[&board, &item, &column],
        )
        .map_err(failed)?
        .and_then(|r| r.get::<_, Option<Vec<String>>>(0))
        .unwrap_or_default()
    } else {
        vec![]
    };
    let value = typed(kind, input, voters)?;
    if legacy == Some("name") {
        let C::Text(Some(title)) = value else {
            return Err(INVALID.into());
        };
        let draft = json!({"revision":rev,"title":title});
        return Ok(
            json!({"query":"mutation($boardId:UUID!,$itemId:UUID!,$input:String!){saveCell:saveItem(boardId:$boardId,itemId:$itemId,input:$input){itemId:id revision}}",
            "variables":{"boardId":board,"itemId":item,"input":draft.to_string()}}),
        );
    }
    let draft = CellEdit {
        revision: rev,
        value,
    };
    Ok(
        json!({"query":"mutation($boardId:UUID!,$itemId:UUID!,$columnId:UUID!,$input:String!){saveCell(boardId:$boardId,itemId:$itemId,columnId:$columnId,input:$input){itemId columnId revision}}",
        "variables":{"boardId":board,"itemId":item,"columnId":column,"input":serde_json::to_string(&draft).map_err(failed)?}}),
    )
}

fn typed(kind: &str, input: &Value, voters: Vec<String>) -> Result<C> {
    let allowed: &[&str] = match kind {
        "text" | "long_text" | "extract_info" | "hour" | "color_picker" | "world_clock" => {
            &["text"]
        }
        "email" | "phone" => &["text", "linkText"],
        "status" => &["labelId"],
        "people" => &["people"],
        "dropdown" | "tags" => &["labelIds"],
        "checkbox" | "vote" => &["checked"],
        "number" | "rating" => &["number", "numberText"],
        "date" => &["date", "time"],
        "week" => &["date"],
        "timeline" => &["timelineStart", "timelineEnd"],
        "link" => &["linkUrl", "linkText"],
        "location" => &["locationAddress", "locationLatitude", "locationLongitude"],
        "country" => &["countryCode", "countryName"],
        _ => {
            return Err(
                "VALIDATION: This column is calculated or requires its dedicated operation.".into(),
            );
        }
    };
    for (key, value) in input.as_object().ok_or(INVALID)? {
        if matches!(
            key.as_str(),
            "boardId" | "itemId" | "columnId" | "expectedRevision"
        ) || value.is_null()
        {
            continue;
        }
        if matches!(key.as_str(), "people" | "labelIds")
            && value.as_array().is_some_and(Vec::is_empty)
        {
            continue;
        }
        if !allowed.contains(&key.as_str()) {
            return Err(INVALID.into());
        }
    }
    let text = |k: &str| -> Result<Option<String>> { decode(&input[k]) };
    let list = |k: &str| -> Result<Vec<String>> {
        Ok(decode::<Option<Vec<String>>>(&input[k])?.unwrap_or_default())
    };
    let required = |k: &str| -> Result<String> { text(k)?.ok_or_else(|| INVALID.into()) };
    let number = || -> Result<Option<String>> {
        match (&input["number"], &input["numberText"]) {
            (Value::Null, _) => text("numberText"),
            (Value::Number(n), Value::Null) => Ok(Some(n.to_string())),
            _ => Err(
                "Supply only one numeric value, using numberText to preserve exact digits.".into(),
            ),
        }
    };
    let empty = allowed.iter().all(|k| input[*k].is_null());
    Ok(match kind {
        "text" => C::Text(text("text")?),
        "long_text" => C::LongText(text("text")?),
        "extract_info" => C::ExtractInfo(text("text")?),
        "hour" => C::Hour(text("text")?),
        "color_picker" => C::ColorPicker(text("text")?),
        "world_clock" => C::WorldClock(text("text")?),
        "status" => C::Status(text("labelId")?),
        "people" => C::People(Some(PeopleValue::new(list("people")?))),
        "dropdown" => C::Dropdown(Some(DropdownValue::new(list("labelIds")?))),
        "tags" => C::Tags(Some(TagsValue::new(list("labelIds")?))),
        "checkbox" => C::Checkbox(decode(&input["checked"])?),
        "vote" => C::Vote(Some(VoteValue::new(voters, decode(&input["checked"])?))),
        "number" => C::Number(number()?),
        "rating" => C::Rating(number()?),
        "week" => C::Week(text("date")?),
        "date" => C::Date(if empty {
            None
        } else {
            let time = text("time")?.map(|s| if s.len() == 5 { format!("{s}:00") } else { s });
            Some(DateValue::new(required("date")?, time))
        }),
        "email" => C::Email(if empty {
            None
        } else {
            Some(EmailValue::new(required("text")?, text("linkText")?))
        }),
        "phone" => C::Phone(if empty {
            None
        } else {
            Some(PhoneValue::new(required("text")?, text("linkText")?))
        }),
        "link" => C::Link(if empty {
            None
        } else {
            Some(LinkValue::new(required("linkUrl")?, text("linkText")?))
        }),
        "timeline" => C::Timeline(if empty {
            None
        } else {
            Some(TimelineValue::new(
                required("timelineStart")?,
                required("timelineEnd")?,
            ))
        }),
        "country" => C::Country(if empty {
            None
        } else {
            Some(CountryValue::new(
                required("countryCode")?,
                required("countryName")?,
            ))
        }),
        "location" => C::Location(if empty {
            None
        } else {
            Some(LocationValue::new(
                required("locationAddress")?,
                required("locationLatitude")?,
                required("locationLongitude")?,
            ))
        }),
        _ => return Err(INVALID.into()),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ItemInput {
    id: Uuid,
    expected_revision: i32,
    name: String,
    group_id: String,
    status: Option<i32>,
    category: Option<i32>,
    priority: Option<i32>,
    approved: bool,
    assigned: Vec<String>,
    due: Option<String>,
    completed: Option<String>,
    changed_fields: Option<Vec<String>>,
    board_id: Option<Uuid>,
    parent_item_id: Option<Uuid>,
}
fn rename(board: Uuid, item: Uuid, revision: i64, title: &str) -> Value {
    let draft = json!({"revision":revision,"title":title});
    json!({"query":"mutation($boardId:UUID!,$itemId:UUID!,$input:String!){saveItem(boardId:$boardId,itemId:$itemId,input:$input){id title revision}}",
        "variables":{"boardId":board,"itemId":item,"input":draft.to_string()}})
}
fn item(db: &mut Client, actor: &Actor, hub: &Hub, input: ItemInput) -> Result<Value> {
    const FIELDS: [&str; 9] = [
        "name",
        "groupId",
        "status",
        "category",
        "priority",
        "approved",
        "assigned",
        "due",
        "completed",
    ];
    let id = ItemId::new(input.id).ok_or(INVALID)?;
    let rev = i64::from(input.expected_revision);
    let create = rev == 0;
    if rev < 0
        || input.changed_fields.as_ref().is_some_and(|fs| {
            fs.len() > FIELDS.len() || fs.iter().any(|f| !FIELDS.contains(&f.as_str()))
        })
    {
        return Err(INVALID.into());
    }
    let changed = |field: &str| {
        create
            || input
                .changed_fields
                .as_ref()
                .is_none_or(|fs| fs.iter().any(|f| f == field))
    };
    let board = match input.board_id {
        Some(b) => b,
        None if !create => super::reads::item_board(db, actor, &json!(input.id), &Value::Null)?,
        None => Uuid::from_u128(0x22222222_2222_4222_8222_222222222222),
    };
    if !create
        && input
            .changed_fields
            .as_ref()
            .is_some_and(|f| f.len() == 1 && f[0] == "name")
    {
        return Ok(rename(board, input.id, rev, &input.name));
    }
    if create
        && input.parent_item_id.is_none()
        && !input.approved
        && input.assigned.is_empty()
        && input.status.is_none()
        && input.category.is_none()
        && input.priority.is_none()
        && input.due.is_none()
        && input.completed.is_none()
    {
        let draft = json!({"id":input.id,"group_id":input.group_id,"title":input.name});
        return Ok(
            json!({"query":"mutation($boardId:UUID!,$input:String!){saveItem(boardId:$boardId,input:$input){id title revision groupId parentItemId}}",
            "variables":{"boardId":board,"input":draft.to_string()}}),
        );
    }
    // Compound snapshots cannot be split into a sequence of GraphQL commits.
    let _guard = hub.mutations.lock().map_err(failed)?;
    let mut tx = db.transaction().map_err(failed)?;
    let (b, a) = authorize(&mut tx, actor, board, Operation::SelectedWrite)?;
    let actor_name = crate::history_actor_name(&mut tx, a.id).map_err(status)?;
    let apply = if create {
        let saved = match input.parent_item_id {
            Some(parent) => store::create_subitem(
                &mut tx,
                b,
                ItemId::new(parent).ok_or(INVALID)?,
                id,
                a.id,
                &input.name,
            ),
            None => store::create_group_item(&mut tx, b, &input.group_id, id, a.id, &input.name),
        }
        .map_err(|e| match e {
            store::CreateError::Database(_) => FAILED,
            store::CreateError::Collision => CONFLICT,
            _ => INVALID,
        })?;
        if saved.created && saved.group_id != input.group_id {
            return Err("Subitems remain in their parent's group.".into());
        }
        saved.created
    } else {
        let row = tx.query_opt("SELECT revision,parent_item_id,group_id FROM board_items WHERE board_id=$1 AND id=$2 AND state=0 FOR UPDATE", &[&board, &input.id]).map_err(failed)?.ok_or(ACCESS)?;
        let current: i64 = row.get(0);
        if rev > current || (input.changed_fields.is_none() && rev != current) {
            return Err(CONFLICT.into());
        }
        if changed("groupId") {
            if row.get::<_, Option<Uuid>>(1).is_some() && row.get::<_, &str>(2) != input.group_id {
                return Err(INVALID.into());
            }
            let (_, previous, children) =
                store::move_group_item_with_previous(&mut tx, b, id, &input.group_id, rev)
                    .map_err(|_| CONFLICT)?;
            if previous != input.group_id {
                let mut ids = vec![input.id];
                let mut old = vec![previous.clone()];
                for child in children {
                    ids.push(child.id);
                    old.push(child.previous_group);
                }
                history::record_group_moves(
                    &mut tx,
                    b,
                    a.id,
                    &actor_name,
                    &input.group_id,
                    &ids,
                    &old,
                )
                .map_err(failed)?;
                automation::apply(
                    &mut tx,
                    b,
                    id,
                    automation::Event::column_changed(
                        a.id,
                        "Group",
                        Some(previous),
                        Some(input.group_id.clone()),
                        None,
                    ),
                )
                .map_err(failed)?;
            }
        }
        if changed("name") {
            let (saved, renamed, before) =
                history::rename_item(&mut tx, b, id, rev, &input.name, a.id, &actor_name)
                    .map_err(|e| status(crate::name_status(e)))?;
            if renamed {
                automation::apply(
                    &mut tx,
                    b,
                    id,
                    automation::Event::renamed(a.id, &before, &saved.title),
                )
                .map_err(failed)?;
            }
        }
        true
    };
    if apply {
        for field in &FIELDS[2..] {
            if !changed(field) {
                continue;
            }
            let label = |n: Option<i32>| C::Status(n.map(|v| v.to_string()));
            let date = |s: &Option<String>| C::Date(s.clone().map(|d| DateValue::new(d, None)));
            let value = match *field {
                "status" => label(input.status),
                "category" => label(input.category),
                "priority" => label(input.priority),
                "approved" => C::Checkbox(Some(input.approved)),
                "assigned" => C::People(
                    (!input.assigned.is_empty()).then(|| PeopleValue::new(input.assigned.clone())),
                ),
                "due" => date(&input.due),
                "completed" => date(&input.completed),
                _ => return Err(INVALID.into()),
            };
            let neutral = matches!(
                value,
                C::Status(None) | C::Date(None) | C::People(None) | C::Checkbox(Some(false))
            );
            if create && neutral {
                continue;
            }
            let Some(row) = tx.query_opt("SELECT id FROM board_columns WHERE board_id=$1 AND legacy_field=$2 AND state=0 FOR SHARE", &[&board, field]).map_err(failed)? else {
                if neutral {
                    continue;
                }
                return Err(format!("VALIDATION: This board has no {field} column."));
            };
            let col: Uuid = row.get(0);
            if *field == "approved" {
                let current = tx.query_opt("SELECT checked_value FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3", &[&board, &input.id, &col]).map_err(failed)?.and_then(|r| r.get::<_, Option<bool>>(0)).unwrap_or(false);
                if current == input.approved {
                    continue;
                }
            }
            let native = column_cells::to_value(value).map_err(|e| status(e.wire().0))?;
            let native = column_cells::authorize_value(&mut tx, b, col, id, a.role, native)
                .map_err(|e| status(e.wire().0))?;
            let snapshot =
                store::current_item(&mut tx, b, id).map_err(|e| status(crate::name_status(e)))?;
            let saved = store::save_cell(&mut tx, b, col, id, snapshot.revision, native)
                .map_err(|e| status(column_cells::error(e).wire().0))?;
            if !create {
                column_cells::finish_cell_save(&mut tx, b, col, id, a.id, saved)
                    .map_err(|e| status(e.wire().0))?;
            }
        }
        if create {
            automation::apply(&mut tx, b, id, automation::Event::item_created(a.id))
                .map_err(failed)?;
        }
    }
    let saved = store::current_item(&mut tx, b, id).map_err(|e| status(crate::name_status(e)))?;
    tx.commit().map_err(failed)?;
    hub.publish_board(
        db,
        if create {
            ChangeKind::ItemCreated
        } else {
            ChangeKind::BoardChanged
        },
        board,
        input.id,
    );
    Ok(
        json!({"variables":{"boardId":board,"itemId":input.id},"data":{"saveItem":{"id":input.id,"boardId":board,"title":saved.title,"revision":saved.revision}}}),
    )
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BatchInput {
    operation_id: Uuid,
    board_id: Uuid,
    expected_board_revision: i32,
    items: Vec<Selected>,
    action: String,
    destination_board_id: Option<Uuid>,
    destination_group_id: Option<String>,
    parent_item_id: Option<Uuid>,
    column_mappings: Option<Vec<Mapping>>,
    before_item_id: Option<Uuid>,
    after_item_id: Option<Uuid>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selected {
    id: Uuid,
    expected_revision: i32,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Mapping {
    source_column_id: Uuid,
    target_column_id: Option<Uuid>,
}

fn batch(db: &mut Client, actor: &Actor, hub: &Hub, input: BatchInput) -> Result<Value> {
    let action = match input.action.to_ascii_uppercase().as_str() {
        "DUPLICATE" => "DUPLICATE",
        "ARCHIVE" => "ARCHIVE",
        "DELETE" => "DELETE",
        "RESTORE" => "RESTORE",
        "MOVE" => "MOVE",
        "CONVERT_TO_SUBITEM" | "CONVERTTOSUBITEM" => "CONVERT_TO_SUBITEMS",
        "CONVERT_TO_ITEM" | "CONVERTTOITEM" => "CONVERT_TO_ITEMS",
        _ => return Err(INVALID.into()),
    };
    let anchor = input.before_item_id.or(input.after_item_id);
    let mut ids = std::collections::HashSet::new();
    if input.operation_id.is_nil()
        || input.board_id.is_nil()
        || input.expected_board_revision < 1
        || !(1..=10000).contains(&input.items.len())
        || input
            .items
            .iter()
            .any(|i| i.id.is_nil() || i.expected_revision < 1 || !ids.insert(i.id))
        || (anchor.is_some()
            && (action != "MOVE"
                || (input.before_item_id.is_some() && input.after_item_id.is_some())))
        || anchor.is_some_and(|id| ids.contains(&id) || id.is_nil())
    {
        return Err(INVALID.into());
    }
    let mappings = input.column_mappings.as_ref().map(|list| {
        list.iter()
            .map(|m| store::ColumnMapping {
                source_column_id: m.source_column_id,
                target_column_id: m.target_column_id,
            })
            .collect::<Vec<_>>()
    });
    if action == "RESTORE"
        || (action == "MOVE" && (anchor.is_some() || input.parent_item_id.is_some()))
    {
        return compound_batch(
            db,
            actor,
            hub,
            &input,
            mappings.as_deref().unwrap_or_default(),
        );
    }
    let items = input
        .items
        .iter()
        .map(|i| json!({"id":i.id,"revision":i.expected_revision}))
        .collect::<Vec<_>>();
    let mut draft = json!({"operation_id":input.operation_id,"board_revision":input.expected_board_revision,"items":items});
    if !matches!(action, "ARCHIVE" | "DELETE") {
        draft["group_id"] = json!(input.destination_group_id);
        draft["parent_item_id"] = json!(input.parent_item_id);
        draft["destination_board_id"] = json!(input.destination_board_id);
        draft["column_mappings"] = json!(mappings);
    }
    Ok(
        json!({"query":"mutation($boardId:UUID!,$action:String!,$input:String!){changeItems(boardId:$boardId,action:$action,input:$input){boardId operationId affectedIds destinationBoardId}}",
        "variables":{"boardId":input.board_id,"action":action,"input":draft.to_string()}}),
    )
}

// Atomic restore and anchored moves combine native commands. Bind the caller's
// operation ID to the entire selection and anchor, including on a lost reply.
fn compound_batch(
    db: &mut Client,
    actor: &Actor,
    hub: &Hub,
    input: &BatchInput,
    mappings: &[store::ColumnMapping],
) -> Result<Value> {
    let restore = input.action.eq_ignore_ascii_case("restore");
    let source = input.board_id;
    let dest = if restore {
        source
    } else {
        input.destination_board_id.unwrap_or(source)
    };
    let _guard = hub.mutations.lock().map_err(failed)?;
    let mut tx = db.transaction().map_err(failed)?;
    let (b, a) = authorize(
        &mut tx,
        actor,
        source,
        if restore || source != dest {
            Operation::SelectedOwner
        } else {
            Operation::SelectedWrite
        },
    )?;
    let destination = BoardId::new(dest).ok_or(INVALID)?;
    if source != dest {
        access::authorize(&mut tx, &a, destination, Operation::SelectedWrite).map_err(status)?;
    }
    let version = i64::from(input.expected_board_revision);
    let selected: Vec<_> = input
        .items
        .iter()
        .map(|i| (i.id, i64::from(i.expected_revision)))
        .collect();
    let (ids, revisions): (Vec<_>, Vec<_>) = selected.iter().copied().unzip();
    let payload = serde_json::to_string(input).map_err(failed)?;
    let result = json!({"variables":{"boardId":source},"data":{"changeItems":{"boardId":source,"operationId":input.operation_id,"affectedIds":ids,"destinationBoardId":dest}}});
    if let Some(row) = tx
        .query_opt(
            "SELECT actor_id=$2 AND board_id=$3 AND selection_payload IS NOT DISTINCT FROM $4
        FROM group_reorder_receipts WHERE operation_id=$1",
            &[&input.operation_id, &a.id, &source, &payload],
        )
        .map_err(failed)?
    {
        return if row.get(0) {
            Ok(result)
        } else {
            Err(CONFLICT.into())
        };
    }
    let actor_name = crate::history_actor_name(&mut tx, a.id).map_err(status)?;
    if restore {
        for (offset, (uuid, rev)) in selected.iter().enumerate() {
            let state: i32 = tx
                .query_opt(
                    "SELECT state FROM board_items WHERE board_id=$1 AND id=$2",
                    &[&source, uuid],
                )
                .map_err(failed)?
                .ok_or(CONFLICT)?
                .get(0);
            let action = match state {
                1 => store::Lifecycle::Restore,
                2 => store::Lifecycle::RestoreDeleted,
                _ => return Err(CONFLICT.into()),
            };
            store::transition_root(
                &mut tx,
                a.id,
                &actor_name,
                b,
                ItemId::new(*uuid).ok_or(INVALID)?,
                &store::RootCommand {
                    operation: Uuid::new_v4(),
                    board_revision: version + offset as i64,
                    item_revision: *rev,
                    action,
                },
            )
            .map_err(|_| CONFLICT)?;
        }
    } else {
        let group = input.destination_group_id.as_deref().ok_or(INVALID)?;
        if let Some(parent) = input.parent_item_id {
            if source != dest
                || tx
                    .query_one(
                        "SELECT count(*) FROM board_items i JOIN board_items p ON p.id=i.parent_item_id
                WHERE i.board_id=$1 AND i.id=ANY($2) AND i.group_id=$3 AND i.parent_item_id=$4 AND p.board_id=$1 AND p.group_id=$3 AND p.state=0 AND p.parent_item_id IS NULL",
                        &[&source, &ids, &group, &parent],
                    )
                    .map_err(failed)?
                    .get::<_, i64>(0)
                    != ids.len() as i64
            {
                return Err(CONFLICT.into());
            }
        }
        if source == dest {
            store::move_selected_items(
                &mut tx,
                a.id,
                &actor_name,
                b,
                &store::SelectionMove {
                    operation: Uuid::new_v4(),
                    group,
                    board_revision: version,
                    items: &selected,
                },
            )
            .map_err(|_| CONFLICT)?;
        } else {
            tx.batch_execute("SET CONSTRAINTS item_updates_board_id_item_id_fkey DEFERRED")
                .map_err(failed)?;
            let (_, moved) = store::change_selection(
                &mut tx,
                a.id,
                b,
                &store::SelectionChange {
                    operation: Uuid::new_v4(),
                    board_revision: version,
                    items: &selected,
                    tool: store::SelectionTool::Transfer {
                        board: dest,
                        group,
                        mappings,
                    },
                },
            )
            .map_err(|_| CONFLICT)?;
            tx.execute(
                "UPDATE item_updates SET board_id=$1 WHERE board_id=$2 AND item_id=ANY($3)",
                &[&dest, &source, &moved],
            )
            .map_err(failed)?;
            tx.execute(
                "UPDATE scheduled_updates SET board_id=$1 WHERE board_id=$2 AND item_id=ANY($3)",
                &[&dest, &source, &moved],
            )
            .map_err(failed)?;
        }
        if let Some(mut anchor) = input.before_item_id.or(input.after_item_id) {
            if tx.query_opt("SELECT 1 FROM board_items WHERE board_id=$1 AND id=$2 AND group_id=$3 AND state=0 AND parent_item_id IS NOT DISTINCT FROM $4", &[&dest, &anchor, &group, &input.parent_item_id]).map_err(failed)?.is_none() {
                return Err(CONFLICT.into());
            }
            let mut after = input.after_item_id.is_some();
            for uuid in &ids {
                let row = tx.query_opt("SELECT b.revision,i.revision,i.parent_item_id FROM boards b JOIN board_items i ON b.id=i.board_id WHERE b.id=$1 AND i.id=$2", &[&dest, uuid]).map_err(failed)?.ok_or(CONFLICT)?;
                if row.get::<_, Option<Uuid>>(2) != input.parent_item_id {
                    return Err(INVALID.into());
                }
                store::reorder_group_item(
                    &mut tx,
                    a.id,
                    destination,
                    ItemId::new(*uuid).ok_or(INVALID)?,
                    &store::Reorder {
                        operation: Uuid::new_v4(),
                        group,
                        anchor,
                        after,
                        board_revision: row.get(0),
                        item_revision: row.get(1),
                    },
                )
                .map_err(|_| CONFLICT)?;
                after = true;
                anchor = *uuid;
            }
        }
        if source == dest {
            for uuid in &ids {
                automation::apply(
                    &mut tx,
                    b,
                    ItemId::new(*uuid).ok_or(INVALID)?,
                    automation::Event::column_changed(
                        a.id,
                        "Group",
                        None,
                        Some(group.to_owned()),
                        Some(format!("selection:{}", input.operation_id)),
                    ),
                )
                .map_err(failed)?;
            }
        }
    }
    if tx
        .execute(
            "INSERT INTO group_reorder_receipts(operation_id,actor_id,board_id,board_revision,selected_ids,selected_revisions,selection_payload,affected_ids,group_id)
        VALUES($1,$2,$3,$4,$5,$6,$7,$5,'selection') ON CONFLICT DO NOTHING",
            &[&input.operation_id, &a.id, &source, &version, &ids, &revisions, &payload],
        )
        .map_err(failed)?
        != 1
    {
        return Err(CONFLICT.into());
    }
    tx.commit().map_err(failed)?;
    hub.publish_board(db, ChangeKind::BoardChanged, source, Uuid::nil());
    if source != dest {
        hub.publish_board(db, ChangeKind::BoardChanged, dest, Uuid::nil())
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuesday_cell_values_preserve_precision_and_reject_mismatched_fields() {
        let exact = "123456789012345678.123456";
        assert_eq!(
            typed("number", &json!({"numberText":exact}), vec![]).unwrap(),
            C::Number(Some(exact.into()))
        );
        assert!(typed("number", &json!({"number":2,"numberText":"3"}), vec![]).is_err());
        assert!(typed("status", &json!({"text":"Not a label"}), vec![]).is_err());
        assert!(typed("vote", &json!({"people":["another user"]}), vec![]).is_err());
        assert_eq!(
            typed("date", &json!({"date":"2026-12-16","time":"08:20"}), vec![]).unwrap(),
            C::Date(Some(DateValue::new(
                "2026-12-16".into(),
                Some("08:20:00".into())
            )))
        );
    }
}
