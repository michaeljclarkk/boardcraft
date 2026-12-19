use super::*;
use crate::access::{self, Operation};
use uuid::Uuid;

const MISSING: &str = "Item or board unavailable.";
pub(super) fn item_board(
    db: &mut Client,
    actor: &Actor,
    id: &Value,
    board: &Value,
) -> Result<Uuid, String> {
    let item = Uuid::parse_str(id.as_str().unwrap_or_default()).map_err(|_| MISSING)?;
    let mut tx = db.transaction().map_err(|_| MISSING)?;
    let account = actor.resolve(&mut tx).map_err(|_| MISSING)?;
    let b: Uuid = tx
        .query_opt(
            "SELECT board_id FROM board_items WHERE id=$1 AND state=0",
            &[&item],
        )
        .map_err(|_| MISSING)?
        .ok_or(MISSING)?
        .get(0);
    if !board.is_null() && board != &json!(b) {
        return Err(MISSING.into());
    }
    access::authorize(
        &mut tx,
        &account,
        BoardId::new(b).ok_or(MISSING)?,
        Operation::SelectedRead,
    )
    .map_err(|_| MISSING)?;
    Ok(b)
}

pub(super) fn search_input(input: &Value) -> Result<String, String> {
    let Some(map) = input.as_object() else {
        return Err("Expected search input".into());
    };
    let mut data = json!({});
    for (k, v) in map {
        let mut name = String::new();
        for c in k.chars() {
            if c.is_ascii_uppercase() {
                name.push('_')
            }
            name.push(c.to_ascii_lowercase())
        }
        if v.is_null() {
            continue;
        }
        let convert = |v: &Value| json!(v.as_str().unwrap_or_default().to_ascii_lowercase());
        data[name] = match k.as_str() {
            "mode" | "relation" | "sort" => convert(v),
            "types" | "postFilters" | "fileTypes" => json!(
                v.as_array()
                    .ok_or("Expected search list")?
                    .iter()
                    .map(convert)
                    .collect::<Vec<_>>()
            ),
            _ => v.clone(),
        };
    }
    Ok(data.to_string())
}
fn role_name(role: &str) -> &str {
    match role {
        "member" => "Member",
        "owner" => "Owner",
        "viewer" => "Viewer",
        "guest" => "Guest",
        other => other,
    }
}

fn cell(c: &Value) -> Value {
    let value = &c["value"]["value"];
    let mut out = json!({"columnId":c["columnId"]});
    for (k, src) in [
        ("text", "text"),
        ("labelId", "text"),
        ("labelIds", "labelIds"),
        ("people", "people"),
        ("date", "date"),
        ("checked", "checked"),
        ("number", "text"),
        ("numberText", "text"),
        ("timelineStart", "start"),
        ("timelineEnd", "end"),
        ("time", "time"),
        ("linkUrl", "url"),
        ("linkText", "label"),
        ("locationAddress", "address"),
        ("locationLatitude", "latitude"),
        ("locationLongitude", "longitude"),
        ("countryCode", "code"),
        ("countryName", "name"),
    ] {
        let kind = c["value"]["kind"].as_str().unwrap_or_default();
        out[k] = match k {
            "labelId" if kind != "status" => Value::Null,
            "number" | "numberText" if kind != "number" => Value::Null,
            "number" => value[src]
                .as_str()
                .and_then(|s| s.parse::<serde_json::Number>().ok())
                .map(Value::Number)
                .unwrap_or_default(),
            "text" if matches!(kind, "number" | "status") => Value::Null,
            "text" if value[src].is_null() => value["html"].clone(),
            _ => value[src].clone(),
        };
    }
    out
}

fn item(row: &Value, b: Uuid, table: &Value, extra: &Value) -> Value {
    let mut item = json!({"id":row["id"],"boardId":b,"parentItemId":row["parentItemId"],"name":row["title"],"groupId":row["groupId"],"revision":row["revision"],"state":extra["state"],"subitemCount":extra["count"],"createdAt":extra["createdAt"],"approved":false,"assigned":[],"status":null,"category":null,"priority":null,"due":null,"completed":null});
    let mut cells = Vec::new();
    if let Some(values) = table["cells"].as_array() {
        for c in values.iter().filter(|c| c["itemId"] == row["id"]) {
            let v = cell(c);
            if let Some(key) = table["columns"]
                .as_array()
                .and_then(|columns| columns.iter().find(|x| x["id"] == c["columnId"]))
                .and_then(|x| x["legacyField"].as_str())
            {
                match key {
                    "approved" => item[key] = json!(v["checked"] == true),
                    "assigned" if !v["people"].is_null() => item[key] = v["people"].clone(),
                    "due" | "completed" => item[key] = v["date"].clone(),
                    "status" | "category" | "priority" => {
                        item[key] = json!(v["labelId"].as_str().and_then(|s| s.parse::<i32>().ok()))
                    }
                    _ => (),
                }
            }
            cells.push(v);
        }
    }
    item["cells"] = json!(cells);
    item
}
pub(super) fn post(mut post: Value, id: &Value) -> Value {
    post["itemId"] = id.clone();
    post["bodySource"] = post["body"].take();
    post["mentions"] = post["mentionIds"].take();
    post.as_object_mut()
        .unwrap()
        .retain(|k, _| !matches!(k.as_str(), "body" | "mentionIds"));
    post
}

pub(super) fn shape(
    db: &mut Client,
    actor: &Actor,
    name: &str,
    args: &Value,
    mut data: Value,
) -> Result<Value, String> {
    if name == "search" {
        let mut page: Value = serde_json::from_str(data["globalSearch"].as_str().ok_or(MISSING)?)
            .map_err(|_| MISSING)?;
        let mut results = vec![];
        for r in page["results"].as_array().ok_or(MISSING)? {
            results.push(json!({"key":r["key"],"kind":r["kind"].as_str().unwrap_or_default().to_uppercase(),"title":r["title"],"snippet":r["snippet"],"href":r["href"],"boardId":r["board_id"],"boardName":r["board_name"],"itemId":r["item_id"],"postId":r["post_id"],"fileId":r["file_id"],"archived":r["archived"]}))
        }
        return Ok(
            json!({"globalSearch":{"results":results,"offset":page["offset"],"totalCount":page["total_count"],"hasMore":page["has_more"],"issues":page["issues"].take()}}),
        );
    }
    if name == "get_user_context" {
        if let Some(role) = data["navigation"]["me"]["role"].as_str() {
            data["navigation"]["me"]["role"] = json!(role_name(role));
        }
        return Ok(data);
    }
    let id = Uuid::parse_str(args["boardId"].as_str().unwrap_or_default()).map_err(|_| MISSING)?;
    let b = BoardId::new(id).ok_or(MISSING)?;
    let mut tx = db.transaction().map_err(|_| MISSING)?;
    let a = actor.resolve(&mut tx).map_err(|_| MISSING)?;
    access::authorize(&mut tx, &a, b, Operation::SelectedRead).map_err(|_| MISSING)?;
    if name == "get_board_info" {
        let mut board = data["board"].take();
        let mut cols = data["columns"]["columns"].take();
        for c in cols.as_array_mut().ok_or(MISSING)? {
            c["name"] = c["title"].take();
            c["defaultLabelId"] = Value::Null;
            if c["kind"] == "status" {
                let column =
                    Uuid::parse_str(c["id"].as_str().ok_or(MISSING)?).map_err(|_| MISSING)?;
                let labels = boardcraft_board::columns::read_status_labels(&mut tx, b, column)
                    .map_err(|_| MISSING)?;
                c["labels"]=json!(labels.iter().enumerate().map(|(i,l)|json!({"id":l.key,"name":l.label,"color":l.color,"position":i,"state":format!("{:?}",l.state).to_uppercase()})).collect::<Vec<_>>());
            } else if let Some(labels) = c["labels"].as_array_mut() {
                for l in labels {
                    l["state"] = json!(if l["archived"] == true {
                        "ARCHIVED"
                    } else {
                        "ACTIVE"
                    });
                }
            }
            c["kind"] = json!(c["kind"].as_str().unwrap_or_default().to_uppercase());
        }
        board["columns"] = cols;
        board["views"] = data["viewCatalog"]["views"].take();
        board["viewSelectionRevision"] = data["viewCatalog"]["selectionRevision"].take();
        board["selectedViewId"] = data["viewCatalog"]["selectedViewId"].take();
        board["totalMatches"] = json!(
            board["groups"]
                .as_array()
                .ok_or(MISSING)?
                .iter()
                .filter_map(|g| g["itemCount"].as_i64())
                .sum::<i64>()
        );
        board["viewIssues"] = board["issues"].take();
        let guest = a.role == boardcraft_account::Role::Guest;
        let mut people = Vec::new();
        for r in tx.query("SELECT a.id,a.username,a.role FROM accounts a
            WHERE active AND (NOT $2 OR a.id=$3 OR EXISTS(SELECT FROM board_policies b WHERE b.board_id=$1 AND b.creator_id=a.id)
            OR EXISTS(SELECT FROM board_subscribers s WHERE s.board_id=$1 AND s.account_id=a.id))
            ORDER BY lower(a.username),a.id",&[&id,&guest,&a.id]).map_err(|_|MISSING)?{
            let role=role_name(r.get(2));
            people.push(json!({"id":r.get::<_,Uuid>(0),"name":r.get::<_,String>(1),"role":role,
                "canAssign":matches!(role,"Owner"|"Member"),"canMention":true}));
        }
        if !guest {
            for p in boardcraft_board::views::view_principals(&mut tx, b, a.id, &[])
                .map_err(|_| MISSING)?
                .into_iter()
                .filter(|p| p.kind == "Team")
            {
                let name = if p.eligible {
                    p.name
                } else {
                    format!("{} (deleted team)", p.name)
                };
                people.push(json!({"id":p.id,"name":name,"role":"Team","canAssign":p.eligible,"canMention":p.eligible}));
            }
        }
        board["people"] = Value::Array(people);
        return Ok(json!({"board":board}));
    }
    let mut extra = json!({});
    let rows = if name == "get_item" {
        vec![data["mainTableItem"].clone()]
    } else {
        data["mainTableWindow"]["items"]
            .as_array()
            .ok_or(MISSING)?
            .clone()
    };
    let ids: Vec<_> = rows
        .iter()
        .filter_map(|r| r["id"].as_str()?.parse::<Uuid>().ok())
        .collect();
    for row in tx.query("SELECT i.id,to_char(i.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'), (SELECT count(*) FROM board_items c WHERE c.board_id=i.board_id AND c.parent_item_id=i.id AND c.state=0),i.state::int FROM board_items i WHERE i.board_id=$1 AND i.id=ANY($2)",&[&id,&ids]).map_err(|_|MISSING)?{
    extra[row.get::<_,Uuid>(0).to_string()]=json!({"createdAt":row.get::<_,Option<String>>(1),"count":row.get::<_,i64>(2),"state":match row.get::<_,i32>(3){0=>"ACTIVE",1=>"ARCHIVED",_=>"DELETED"}});
 }
    let table = if name == "get_item" {
        &data["connectionPreview"]["columns"]
    } else {
        &data["mainTableWindow"]["columns"]
    };
    let items: Vec<_> = rows
        .iter()
        .map(|r| item(r, id, table, &extra[r["id"].as_str().unwrap_or_default()]))
        .collect();
    if name == "get_item" {
        let posts = data["itemConversation"]["posts"]
            .as_array()
            .ok_or(MISSING)?
            .iter()
            .map(|p| post(p.clone(), &args["itemId"]))
            .collect::<Vec<_>>();
        return Ok(
            json!({"item":{"item":items.first().ok_or(MISSING)?,"posts":posts,"files":data["itemFiles"]["files"],"hasMorePosts":data["itemConversation"]["hasMore"],"hasMoreFiles":data["itemFiles"]["hasMore"]}}),
        );
    }
    let count = data["mainTableWindow"]["totalMatches"]
        .as_u64()
        .ok_or(MISSING)?;
    Ok(
        json!({"board":{"board":data["board"]["board"],"items":items,"totalMatches":count,"hasMore":args["offset"].as_u64().unwrap_or(0)+(items.len() as u64) < count,"viewIssues":data["mainTableWindow"]["viewIssues"]}}),
    )
}
