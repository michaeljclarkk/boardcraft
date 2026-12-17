//! The item panel's captured source log. Reading it never replays source changes.
use super::{ConversationError, context};
use crate::{BoardId, ItemId};
use postgres::Transaction;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
};
use uuid::Uuid;

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Entry {
    pub event: String,
    pub id: String,
    pub actor_name: String,
    pub occurred_at: Option<String>,
    pub description: String,
    pub column_name: String,
    pub previous_value: String,
    pub current_value: String,
}

#[non_exhaustive]
pub struct Page {
    pub entries: Vec<Entry>,
    pub has_more: bool,
    pub total_count: u32,
    pub captured_at: Option<String>,
    pub notice: String,
}

fn empty(notice: &str) -> Page {
    Page {
        entries: Vec::new(),
        has_more: false,
        total_count: 0,
        captured_at: None,
        notice: notice.into(),
    }
}

fn text(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        _ => String::new(),
    }
}

fn limited(value: String, maximum: usize) -> String {
    let mut length = 0;
    let end = value.char_indices().find_map(|(index, ch)| {
        length += ch.len_utf16();
        (length > maximum).then_some(index)
    });
    end.map_or(value.clone(), |end| format!("{}…", &value[..end]))
}

fn display(value: &Value, people: &HashMap<String, String>) -> String {
    if let Value::String(value) = value {
        return value.clone();
    }
    if value.is_object() {
        if let Some(label) = value.get("label") {
            if label.is_null() {
                return String::new();
            }
            if let Some(label) = label.as_str() {
                return label.into();
            }
            let label = text(label, "text");
            if !label.is_empty() {
                return label;
            }
        }
        if let Some(choices) = value["chosenValues"].as_array() {
            return choices
                .iter()
                .map(|value| text(value, "name"))
                .collect::<Vec<_>>()
                .join(", ");
        }
        if let Some(principals) = value["personsAndTeams"].as_array() {
            return principals
                .iter()
                .map(|principal| {
                    let id = text(principal, "id");
                    if text(principal, "kind") == "team" {
                        format!("Team {id}")
                    } else {
                        people
                            .get(&id)
                            .cloned()
                            .unwrap_or_else(|| format!("Source user {id}"))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
        }
        if let Some(checked) = value["checked"].as_bool() {
            return if checked { "Checked" } else { "Unchecked" }.into();
        }
        for key in ["text", "name", "title", "date", "value", "checked"] {
            let value = text(value, key);
            if !value.is_empty() {
                return value;
            }
        }
    }
    value.to_string()
}

fn pick(data: &Value, people: &HashMap<String, String>, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| data.get(key).filter(|value| !value.is_null()))
        .map(|value| limited(display(value, people), 2000))
        .unwrap_or_default()
}

struct Projected {
    actor: String,
    target: String,
    item: Option<Uuid>,
    entry: Entry,
    timestamp: String,
}

fn bounded_data(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Array(values) => {
            remaining > 0
                && values
                    .iter()
                    .all(|value| bounded_data(value, remaining - 1))
        }
        Value::Object(values) => {
            remaining > 0
                && values
                    .values()
                    .all(|value| bounded_data(value, remaining - 1))
        }
        _ => true,
    }
}

fn project(
    log: &Value,
    source_board: &str,
    items: &HashMap<String, Uuid>,
    people: &HashMap<String, String>,
) -> Option<Projected> {
    let id = text(log, "id");
    if id.is_empty() || id.encode_utf16().count() > 160 {
        return None;
    }
    let raw = log.get("data")?;
    let parsed;
    let data = if let Some(raw) = raw.as_str() {
        if raw.encode_utf16().count() > 100_000 {
            return None;
        }
        parsed = serde_json::from_str::<Value>(raw).ok()?;
        if !bounded_data(&parsed, 32) {
            return None;
        }
        &parsed
    } else {
        raw
    };
    if !data.is_object() {
        return None;
    }
    let mut source_item = text(data, "pulse_id");
    if source_item.is_empty() {
        source_item = text(data, "item_id");
    }
    let source = text(data, "board_id");
    if !source.is_empty() && source != source_board && text(data, "parent_board_id") != source_board
    {
        return None;
    }
    let item = items.get(&source_item).copied();
    if item.is_none()
        && (source != source_board
            || (!source_item.is_empty()
                && pick(data, people, &["pulse_name", "item_name", "pulse"]).is_empty()))
    {
        return None;
    }
    let actor = text(log, "user_id");
    let event = limited(text(log, "event"), 160);
    let column = limited(text(data, "column_title"), 255);
    let description = match event.as_str() {
        "update_column_value" => format!(
            "Changed {}",
            if column.is_empty() {
                "a column"
            } else {
                &column
            }
        ),
        "create_pulse" => "Created the item".into(),
        "delete_pulse" => "Deleted the item".into(),
        "restore_pulse" => "Restored the item".into(),
        "archive_pulse" => "Archived the item".into(),
        "update_name" => "Renamed the item".into(),
        "move_pulse_into_group" | "move_pulse_from_group" => "Moved the item to a group".into(),
        "create_update" => "Posted an update".into(),
        "delete_update" => "Deleted an update".into(),
        "" => "Source activity".into(),
        event => event.replace('_', " "),
    };
    let moved = matches!(
        event.as_str(),
        "move_pulse_into_group" | "move_pulse_from_group"
    );
    let previous = if moved {
        &[
            "source_group",
            "source_group_title",
            "previous_group_title",
            "from_group_title",
        ][..]
    } else {
        &["previous_textual_value", "previous_value", "previous_name"][..]
    };
    let current = if moved {
        &[
            "dest_group",
            "dest_group_title",
            "destination_group_title",
            "group_title",
        ][..]
    } else if event == "create_pulse" {
        &["group_title", "group_name"][..]
    } else {
        &["textual_value", "value", "name"][..]
    };
    Some(Projected {
        actor: limited(actor.clone(), 160),
        target: limited(
            pick(data, people, &["pulse_name", "item_name", "pulse"]),
            1024,
        ),
        item,
        timestamp: text(log, "created_at"),
        entry: Entry {
            event,
            id,
            actor_name: people.get(&actor).cloned().unwrap_or_else(|| {
                if actor.is_empty() {
                    "Unknown source user".into()
                } else {
                    format!("Source user {actor}")
                }
            }),
            occurred_at: None,
            description,
            column_name: column,
            previous_value: pick(data, people, previous),
            current_value: pick(data, people, current),
        },
    })
}

fn manifest(path: &str) -> Result<Value, ConversationError> {
    let file = std::fs::File::open(path).map_err(|_| ConversationError::Invalid)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| ConversationError::Invalid)?;
    let entry = archive
        .by_name("snapshot.json")
        .map_err(|_| ConversationError::Invalid)?;
    let length = entry.size();
    if length == 0 || length > super::super::monday::MAXIMUM_MANIFEST_BYTES {
        return Err(ConversationError::Invalid);
    }
    let mut bytes = Vec::with_capacity(length as usize);
    entry
        .take(length + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ConversationError::Invalid)?;
    if bytes.len() as u64 != length {
        return Err(ConversationError::Invalid);
    }
    serde_json::from_slice(&bytes).map_err(|_| ConversationError::Invalid)
}

fn ensure_index(
    db: &mut Transaction<'_>,
    import: Uuid,
    board: BoardId,
    path: &str,
    hash: &str,
    source_board: &str,
) -> Result<(), ConversationError> {
    let available = Path::new(path).is_file();
    let indexed = db.query_opt("SELECT 1 FROM imported_activity_indexes WHERE import_id=$1 AND content_hash=$2 AND (projection_version>=3 OR NOT $3)", &[&import, &hash, &available])?;
    if indexed.is_some() {
        return Ok(());
    }
    db.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
        &[&format!("activity:{}", import.simple())],
    )?;
    if db.query_opt("SELECT 1 FROM imported_activity_indexes WHERE import_id=$1 AND content_hash=$2 AND (projection_version>=3 OR NOT $3)", &[&import,&hash,&available])?.is_some() { return Ok(()); }
    let root = manifest(path)?;
    if text(&root, "sourceBoardId") != source_board {
        return Err(ConversationError::Invalid);
    }
    let items = db
        .query(
            "SELECT source_id,id FROM board_items WHERE board_id=$1 AND source_id IS NOT NULL",
            &[&board.as_uuid()],
        )?
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    let mut people = HashMap::new();
    if let Some(users) = root["users"].as_array() {
        for user in users {
            people.insert(text(user, "id"), text(user, "name"));
        }
    }
    if let Some(users) = root["people"].as_array() {
        for user in users {
            if text(user, "kind") != "team" {
                people.insert(text(user, "id"), text(user, "name"));
            }
        }
    }
    let logs = root["activityLogs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if logs.len() > 200_000 {
        return Err(ConversationError::Invalid);
    }
    db.execute(
        "DELETE FROM imported_item_activity WHERE import_id=$1",
        &[&import],
    )?;
    db.execute(
        "DELETE FROM imported_activity_indexes WHERE import_id=$1",
        &[&import],
    )?;
    let mut ids = HashSet::new();
    for log in logs {
        let Some(row) = project(log, source_board, &items, &people) else {
            continue;
        };
        if !ids.insert(row.entry.id.clone()) {
            continue;
        }
        // Monday numeric dates are 100 ns ticks since Unix, not .NET year one.
        // PostgreSQL validates other captured date text before any cast.
        db.execute("INSERT INTO imported_item_activity(import_id,id,board_id,item_id,actor_name,occurred_at,description,column_name,previous_value,current_value,source_event,source_actor,target_name)
          VALUES($1,$2,$3,$4,$5,CASE WHEN pg_input_is_valid($6,'bigint') THEN CASE WHEN $6::bigint BETWEEN -621355968000000000 AND 2534023007999999999 THEN TIMESTAMPTZ 'epoch' + (($6::bigint/10)::text || ' microseconds')::interval END WHEN pg_input_is_valid($6,'timestamp with time zone') THEN $6::timestamptz END,$7,$8,$9,$10,$11,NULLIF($12,''),NULLIF($13,''))",
          &[&import,&row.entry.id,&board.as_uuid(),&row.item,&row.entry.actor_name,&row.timestamp,&row.entry.description,&row.entry.column_name,&row.entry.previous_value,&row.entry.current_value,&row.entry.event,&row.actor,&row.target])?;
    }
    let captured = text(&root, "capturedAt");
    let detail = root["coverage"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|value| text(value, "area") == "activity-logs")
        })
        .map(|value| text(value, "details"))
        .unwrap_or_else(|| "Source retention may omit older activity.".into());
    db.execute("INSERT INTO imported_activity_indexes(import_id,content_hash,projection_version,captured_at,coverage) VALUES($1,$2,3,CASE WHEN pg_input_is_valid($3,'timestamp with time zone') THEN $3::timestamptz END,$4)", &[&import,&hash,&captured,&detail])?;
    Ok(())
}

pub fn prepare_board_activity(
    db: &mut Transaction<'_>,
    board: BoardId,
) -> Result<Option<Uuid>, ConversationError> {
    let Some(import)=db.query_opt("SELECT id,source_archive_path,content_hash,source_board_id FROM board_item_imports WHERE board_id=$1 AND state=5 AND format=1 AND configuration->'accountExport' IS NULL ORDER BY updated_at DESC,id DESC LIMIT 1",&[&board.as_uuid()])? else{return Ok(None)};
    let (id, path, hash, source): (Uuid, Option<String>, Option<String>, Option<String>) =
        (import.get(0), import.get(1), import.get(2), import.get(3));
    let (Some(path), Some(hash), Some(source)) = (path, hash, source) else {
        return Ok(None);
    };
    ensure_index(db, id, board, &path, &hash, &source)?;
    Ok(Some(id))
}

pub fn read(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    offset: u32,
    search: &str,
) -> Result<Page, ConversationError> {
    if offset > 200_000 || search.encode_utf16().count() > 200 {
        return Err(ConversationError::Invalid);
    }
    context(db, board, item)?;
    let import = prepare_board_activity(db, board)?;
    let term = search.trim().to_lowercase();
    let predicate = " FROM board_activity_log WHERE board_id=$1 AND item_id=$2 AND ($3='' OR strpos(lower(actor_name),$3)>0 OR strpos(lower(description),$3)>0 OR strpos(lower(column_name),$3)>0 OR strpos(lower(before_value),$3)>0 OR strpos(lower(after_value),$3)>0)";
    let total: i64 = db
        .query_one(
            &format!("SELECT count(*){predicate}"),
            &[&board.as_uuid(), &item.as_uuid(), &term],
        )?
        .get(0);
    let rows=db.query(&format!("SELECT CASE WHEN activity_id IS NULL THEN substr(event_id,8) ELSE event_id END,actor_name,to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),description,column_name,before_value,after_value,CASE WHEN activity_id IS NULL THEN coalesce((SELECT src.source_event FROM imported_item_activity src WHERE src.import_id=$5 AND src.id=substr(event_id,8)),'') ELSE column_name END{predicate} ORDER BY occurred_at DESC NULLS LAST,event_id LIMIT 51 OFFSET $4"),&[&board.as_uuid(),&item.as_uuid(),&term,&i64::from(offset),&import])?;
    let mut page = empty(if total == 0 {
        "No imported activity history is available for this item."
    } else {
        ""
    });
    if let Some(id) = import {
        let metadata=db.query_one("SELECT to_char(captured_at AT TIME ZONE 'UTC','YYYY-MM-DD'),to_char(captured_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),coverage FROM imported_activity_indexes WHERE import_id=$1",&[&id])?;
        page.captured_at = metadata.get(1);
        page.notice = format!(
            "Imported history captured {}. Later changes in the reference app are not part of this source log. {}",
            metadata.get::<_, Option<String>>(0).unwrap_or_default(),
            metadata.get::<_, String>(2)
        );
    }
    Ok(Page {
        has_more: rows.len() > 50,
        total_count: total as u32,
        captured_at: page.captured_at,
        notice: page.notice,
        entries: rows
            .iter()
            .take(50)
            .map(|row| Entry {
                id: row.get(0),
                actor_name: row.get(1),
                occurred_at: row.get(2),
                description: row.get(3),
                column_name: row.get(4),
                previous_value: row.get(5),
                current_value: row.get(6),
                event: row.get(7),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn source_activity_projection_keeps_structured_values_and_proven_child_identity() {
        let item = Uuid::new_v4();
        let items = HashMap::from([("12".into(), item)]);
        let people = HashMap::from([("7".into(), "Alex".into())]);
        let log = json!({"id":"change","user_id":"7","event":"update_column_value","created_at":"12345678","data":{"pulse_id":"12","board_id":"child","parent_board_id":"main","column_title":"Owner","previous_value":{"label":null},"value":{"personsAndTeams":[{"id":"7","kind":"person"},{"id":"8","kind":"team"}]}}});
        let row = project(&log, "main", &items, &people).unwrap();
        assert_eq!(row.item, Some(item));
        assert_eq!(row.entry.actor_name, "Alex");
        assert_eq!(row.entry.description, "Changed Owner");
        assert_eq!(row.entry.previous_value, "");
        assert_eq!(row.entry.current_value, "Alex, Team 8");
        assert!(project(&log, "other", &items, &people).is_none());
        let mut encoded = log.clone();
        encoded["data"] = Value::String(log["data"].to_string());
        assert_eq!(
            project(&encoded, "main", &items, &people)
                .unwrap()
                .entry
                .current_value,
            "Alex, Team 8"
        );
        encoded["data"] = json!("broken");
        assert!(project(&encoded, "main", &items, &people).is_none());
        let mut nested = Value::Null;
        for _ in 0..31 {
            nested = json!([nested]);
        }
        let mut data = log["data"].clone();
        data["nested"] = nested;
        encoded["data"] = json!(data.to_string());
        assert!(project(&encoded, "main", &items, &people).is_some());
        data["nested"] = json!([data["nested"].clone()]);
        encoded["data"] = json!(data.to_string());
        assert!(project(&encoded, "main", &items, &people).is_none());
    }
}
