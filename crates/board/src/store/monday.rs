//! Publication of offline Monday account workbooks and imported relationships.
use crate::{
    BoardId, ItemId,
    store::{
        self, CellValue, ColumnError, ColumnKind, CountryValue, DateValue, EmailValue, LinkValue,
        LocationValue, PhoneValue, TagsValue, TimelineValue,
    },
};
use postgres::Transaction;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use super::item_import::{ItemImportError, rejected};
pub mod account;
pub const MAXIMUM_MANIFEST_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BoardReceipt {
    pub board_id: Uuid,
    pub groups: u32,
    pub columns: u32,
    pub items: u32,
    pub posts: u32,
    pub files: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    LongText,
    Status,
    Number,
    Checkbox,
    Date,
    Link,
    Email,
    Phone,
    Hour,
    Country,
    Week,
    Location,
    Timeline,
    Tags,
    People,
    Files,
    Connect,
}

fn monday_kind(value: &str) -> Kind {
    match value {
        "long_text" | "text_content" => Kind::LongText,
        "status" | "color" => Kind::Status,
        "numbers" | "number" => Kind::Number,
        "checkbox" => Kind::Checkbox,
        "date" => Kind::Date,
        "link" | "url" => Kind::Link,
        "email" => Kind::Email,
        "phone" => Kind::Phone,
        "hour" => Kind::Hour,
        "country" => Kind::Country,
        "week" => Kind::Week,
        "location" => Kind::Location,
        "timeline" => Kind::Timeline,
        "tags" => Kind::Tags,
        "people" => Kind::People,
        "files" => Kind::Files,
        "board_relation" | "connect_boards" | "dependency" => Kind::Connect,
        _ => Kind::Text,
    }
}

fn column_kind(kind: Kind) -> ColumnKind {
    match kind {
        Kind::Text | Kind::Connect => ColumnKind::Text,
        Kind::People => ColumnKind::People,
        Kind::LongText => ColumnKind::LongText,
        Kind::Status => ColumnKind::Status,
        Kind::Number => ColumnKind::Number,
        Kind::Checkbox => ColumnKind::Checkbox,
        Kind::Date => ColumnKind::Date,
        Kind::Link => ColumnKind::Link,
        Kind::Email => ColumnKind::Email,
        Kind::Phone => ColumnKind::Phone,
        Kind::Hour => ColumnKind::Hour,
        Kind::Country => ColumnKind::Country,
        Kind::Week => ColumnKind::Week,
        Kind::Location => ColumnKind::Location,
        Kind::Timeline => ColumnKind::Timeline,
        Kind::Tags => ColumnKind::Tags,
        Kind::Files => ColumnKind::Files,
    }
}

fn text(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|value| match value {
            serde_json::Value::String(text) => Some(text.clone()),
            serde_json::Value::Null => None,
            other => Some(other.to_string()),
        })
        .unwrap_or_default()
}

fn array<'a>(value: &'a serde_json::Value, key: &str) -> &'a [serde_json::Value] {
    value
        .get(key)
        .and_then(|value| value.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn parse_cell(value: &serde_json::Value) -> serde_json::Value {
    let raw = match value.get("value") {
        Some(serde_json::Value::String(text)) => text,
        Some(other) => return other.clone(),
        None => return serde_json::Value::Null,
    };
    serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.clone()))
}

fn stable(import: Uuid, kind: &str, source: &str) -> Uuid {
    let digest = Sha256::digest(format!("{import}:{kind}:{source}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn group_id(value: &str, used: &mut HashSet<String>) -> String {
    let mut id: String = value
        .chars()
        .filter(|value| value.is_ascii_alphanumeric() || *value == '-')
        .take(64)
        .collect();
    if id.is_empty() {
        id = "group".into();
    }
    let base = id.clone();
    let mut number = 1;
    while !used.insert(id.clone()) {
        id = format!("{base}-{number}");
        number += 1;
    }
    id
}

fn bind_people(
    tx: &mut Transaction<'_>,
    people: std::collections::BTreeMap<String, (String, String)>,
) -> Result<HashMap<String, Uuid>, ItemImportError> {
    let mut identities = HashMap::new();
    // Concurrent board publications can discover the same user at once.
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtext('boardcraft.monday_people'))",
        &[],
    )?;
    for (source, (name, email)) in people {
        let alias = format!("email:{email}");
        let matches = tx.query(
            "SELECT account_id FROM monday_people WHERE source_id=$1 OR ($2<>'' AND source_id=$3)
             UNION SELECT id FROM accounts WHERE $2<>'' AND lower(email)=$2",
            &[&source, &email, &alias],
        )?;
        if matches.len() > 1 {
            return Err(rejected(format!(
                "Monday user {source} and their email identify different accounts. Review the directory before retrying."
            )));
        }
        let account = if let Some(row) = matches.first() {
            row.get::<_, Uuid>(0)
        } else if name.is_empty() {
            continue;
        } else {
            let account = stable(Uuid::nil(), "monday-person", &source);
            let mut username = name.clone();
            let mut suffix = 1;
            while tx.query_opt("SELECT 1 FROM accounts WHERE lower(username)=lower($1) OR lower(email)=lower($1) LIMIT 1", &[&username])?.is_some() {
                suffix += 1;
                username = format!("{name} ({suffix})");
            }
            if tx.execute("INSERT INTO accounts(id,username,email,active,role) VALUES($1,$2,$3,false,'member') ON CONFLICT DO NOTHING", &[&account,&username,&email])? == 0 {
                return Err(rejected("A directory identity conflicts with a referenced Monday person. Review the matching name or email before retrying."));
            }
            account
        };
        for key in
            std::iter::once(&source).chain((!email.is_empty() && alias != source).then_some(&alias))
        {
            tx.execute(
                "INSERT INTO monday_people(source_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
                &[key, &account],
            )?;
        }
        identities.insert(source, account);
    }
    Ok(identities)
}

fn save_status_labels(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    source: &serde_json::Value,
) -> Result<HashMap<String, String>, ItemImportError> {
    let settings = text(source, "settings");
    let parsed: serde_json::Value =
        serde_json::from_str(&settings).unwrap_or(serde_json::Value::Null);
    let mut colors = HashMap::new();
    let mut labels = parsed["labels"].as_object().cloned().unwrap_or_default();
    for entry in array(&parsed, "labels") {
        let index = text(entry, "index");
        if !index.is_empty() {
            colors.insert(index.clone(), text(entry, "hex"));
            labels.insert(index, entry["label"].clone());
        }
    }
    let mut by_text = HashMap::new();
    for (key, label) in labels {
        let name = label.as_str().unwrap_or(&key).trim();
        if name.is_empty() {
            continue;
        }
        let accepted = match name {
            "Done" => Some(("done", "#00c875")),
            "Working on it" => Some(("working", "#fdab3d")),
            "Stuck" => Some(("stuck", "#e2445c")),
            _ => None,
        };
        let (accepted_key, color) = match accepted {
            Some(value) => (value.0.to_owned(), value.1),
            None => {
                let id = stable(Uuid::nil(), "label", &format!("{column}:{key}"));
                (format!("l-{id}"), "#579bfc")
            }
        };
        let color = colors
            .get(&key)
            .map(String::as_str)
            .filter(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            })
            .unwrap_or(color);
        crate::columns::save_status_label(
            tx,
            board,
            column,
            &accepted_key,
            Some(name),
            Some(color),
        )
        .map_err(|error| match error {
            crate::columns::Error::Store(error) => ItemImportError::Database(error),
            _ => rejected("A source status label could not be recreated."),
        })?;
        tx.execute(
            "UPDATE status_labels SET monday_source_index=$3 WHERE column_id=$1 AND key=$2",
            &[&column, &accepted_key, &key],
        )?;
        by_text.insert(name.to_owned(), accepted_key);
    }
    Ok(by_text)
}

fn cell_value(
    kind: Kind,
    value: &serde_json::Value,
    source: &serde_json::Value,
    status_keys: &HashMap<String, String>,
) -> Option<CellValue> {
    let _ = value;
    let parsed = parse_cell(source);
    let display = text(source, "text");
    let value_text = match &parsed {
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Null => display.clone(),
        other => other.to_string(),
    };
    match kind {
        Kind::Text | Kind::People | Kind::Connect => {
            if kind == Kind::People {
                let names = array(&parsed, "persons_and_teams")
                    .iter()
                    .map(|value| text(value, "id"))
                    .collect::<Vec<_>>();
                let names = if names.is_empty() {
                    display.clone()
                } else {
                    names.join(", ")
                };
                return (!names.is_empty()).then_some(CellValue::Text(Some(names)));
            }
            let text = if display.is_empty() {
                value_text.clone()
            } else {
                display.clone()
            };
            (!text.is_empty()).then_some(CellValue::Text(Some(text)))
        }
        Kind::LongText => {
            let text = if display.is_empty() {
                value_text
            } else {
                display
            };
            (!text.is_empty()).then_some(CellValue::LongText(Some(text)))
        }
        Kind::Status => {
            let label = if !display.is_empty() {
                display
            } else {
                parsed
                    .get("label")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_owned()
            };
            if label.is_empty() {
                return None;
            }
            let key = status_keys
                .get(&label)
                .cloned()
                .or_else(|| match label.as_str() {
                    "Done" => Some("done".into()),
                    "Working on it" => Some("working".into()),
                    "Stuck" => Some("stuck".into()),
                    _ => None,
                })?;
            Some(CellValue::Status(Some(key)))
        }
        Kind::Number => {
            let number = parsed
                .get("number")
                .map(|value| value.to_string())
                .or_else(|| {
                    parsed
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| (!display.is_empty()).then_some(display))
                })
                .filter(|value| !value.is_empty() && *value != "null");
            number.map(|number| CellValue::Number(Some(number)))
        }
        Kind::Checkbox => {
            let checked = parsed.get("checked").and_then(|value| value.as_bool()).or(
                match display.as_str() {
                    "v" | "true" | "1" => Some(true),
                    "false" | "0" | "" => Some(false),
                    _ => None,
                },
            )?;
            Some(CellValue::Checkbox(Some(checked)))
        }
        Kind::Date => {
            let date = parsed
                .get("date")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
                .or_else(|| (display.len() >= 10).then(|| display[..10].to_owned()))?;
            if date.len() < 10 {
                return None;
            }
            Some(CellValue::Date(Some(DateValue::new(
                date[..10].to_owned(),
                parsed
                    .get("time")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
            ))))
        }
        Kind::Link => {
            let (url, label) = if let Some(value) = parsed.as_object() {
                (
                    text(&serde_json::Value::Object(value.clone()), "url"),
                    Some(text(&serde_json::Value::Object(value.clone()), "text")),
                )
            } else if let Some(value) = parsed.as_str() {
                (value.to_owned(), None)
            } else {
                (display, None)
            };
            (!url.is_empty()).then_some(CellValue::Link(Some(LinkValue::new(
                url,
                label.filter(|label| !label.is_empty()),
            ))))
        }
        Kind::Email => {
            let address = if display.is_empty() {
                value_text
            } else {
                display
            };
            (!address.is_empty()).then_some(CellValue::Email(Some(EmailValue::new(address, None))))
        }
        Kind::Phone => {
            let number = parsed
                .get("phone")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
                .unwrap_or(display);
            (!number.is_empty()).then_some(CellValue::Phone(Some(PhoneValue::new(number, None))))
        }
        Kind::Hour => (!value_text.is_empty()).then_some(CellValue::Hour(Some(value_text))),
        Kind::Country => {
            let code = parsed
                .get("countryCode")
                .and_then(|value| value.as_str())
                .unwrap_or(&display)
                .to_owned();
            (!code.is_empty()).then_some(CellValue::Country(Some(CountryValue::new(
                code.clone(),
                code,
            ))))
        }
        Kind::Week => {
            let week = if display.is_empty() {
                value_text
            } else {
                display
            };
            (!week.is_empty()).then_some(CellValue::Week(Some(week)))
        }
        Kind::Location => {
            let address = parsed
                .get("address")
                .and_then(|value| value.as_str())
                .unwrap_or(&display)
                .to_owned();
            (!address.is_empty()).then_some(CellValue::Location(Some(LocationValue::new(
                address,
                parsed
                    .get("lat")
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                parsed
                    .get("lng")
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            ))))
        }
        Kind::Timeline => {
            let start = parsed
                .get("from")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
            let end = parsed
                .get("to")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
            (!start.is_empty() && !end.is_empty())
                .then_some(CellValue::Timeline(Some(TimelineValue::new(start, end))))
        }
        Kind::Tags => {
            let tags = parsed
                .get("tags")
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            (!tags.is_empty()).then_some(CellValue::Tags(Some(TagsValue::new(tags))))
        }
        Kind::Files => None,
    }
}

fn publish_board(
    tx: &mut Transaction<'_>,
    import: Uuid,
    actor: Uuid,
    manifest: &serde_json::Value,
    identities: &HashMap<String, Uuid>,
    mut progress: impl FnMut(&str, usize, usize) -> bool,
    mut original: impl FnMut(&str) -> Result<Option<Vec<u8>>, ItemImportError>,
) -> Result<BoardReceipt, ItemImportError> {
    let board_json = manifest
        .get("board")
        .ok_or_else(|| rejected("The workbook has no board definition."))?;
    let source_id = text(manifest, "sourceBoardId");
    if text(board_json, "id") != source_id || source_id.is_empty() {
        return Err(rejected(
            "The workbook board identity differs from its source identity.",
        ));
    }
    let name = text(board_json, "name");
    if name.trim().is_empty() {
        return Err(rejected("The source board has no name."));
    }
    let board = BoardId::new(stable(import, "board", &source_id))
        .ok_or_else(|| rejected("Could not allocate the imported board identity."))?;
    if tx
        .query_opt("SELECT 1 FROM boards WHERE id=$1", &[&board.as_uuid()])?
        .is_some()
    {
        return Err(ItemImportError::Conflict(
            "This workbook was already published to a board.".into(),
        ));
    }
    tx.execute(
        "INSERT INTO boards(id,revision) VALUES($1,1)",
        &[&board.as_uuid()],
    )?;
    if !array(board_json, "columns")
        .iter()
        .any(|c| monday_kind(&text(c, "type")) == Kind::Status)
    {
        tx.execute(
            "INSERT INTO board_columns(board_id) VALUES($1)",
            &[&board.as_uuid()],
        )?;
    }
    let mut used_groups = HashSet::new();
    let mut groups = Vec::new();
    for (position, group) in array(board_json, "groups").iter().enumerate() {
        let source = text(group, "id");
        let id = group_id(&source, &mut used_groups);
        let title = text(group, "title");
        let colour = text(group, "color");
        tx.execute(
            "INSERT INTO board_groups(board_id,id,name,position,active,colour,deleted,monday_source_key)
             VALUES($1,$2,$3,$4,true,$5,false,$6)",
            &[
                &board.as_uuid(),
                &id,
                &(if title.is_empty() {
                    format!("Group {}", position + 1)
                } else {
                    title
                }),
                &(position as i64),
                &(if colour.starts_with('#') {
                    colour
                } else {
                    "#579bfc".into()
                }),
                &source,
            ],
        )?;
        groups.push((source, id));
    }
    if groups.is_empty() {
        tx.execute(
            "INSERT INTO board_groups(board_id,id,name,position,active,colour,deleted)
             VALUES($1,'main','Items',0,true,'#579bfc',false)",
            &[&board.as_uuid()],
        )?;
    }
    let default_group = groups
        .first()
        .map(|(_, id)| id.clone())
        .unwrap_or_else(|| "main".into());
    let group_map: HashMap<_, _> = groups.into_iter().collect();

    let mut columns = Vec::new();
    let mut position = 0i64;
    for source in array(board_json, "columns") {
        let source_id = text(source, "id");
        let title = text(source, "title");
        if source_id.is_empty()
            || title.trim().is_empty()
            || matches!(text(source, "type").as_str(), "name" | "subtasks")
        {
            continue;
        }
        let kind = monday_kind(&text(source, "type"));
        let id = stable(import, "column", &source_id);
        // The import owns a brand-new board, so it writes the definition
        // directly. Cell values still go through the typed `save_cell` rules.
        tx.execute(
            "INSERT INTO board_columns(board_id,id,title,kind,position,width,is_imported_connection,monday_source_key)
             VALUES($1,$2,$3,$4,$5,180,$6,$7)",
            &[
                &board.as_uuid(),
                &id,
                &title.chars().take(160).collect::<String>(),
                &column_kind(kind).as_str(),
                &position,
                &(kind==Kind::Connect),
                &source_id,
            ],
        )?;
        if kind == Kind::Connect {
            let mut settings = source["settings"].clone();
            if let Some(raw) = settings.as_str() {
                settings = serde_json::from_str(raw).unwrap_or_default()
            }
            let mut targets = array(&settings, "boardIds")
                .iter()
                .chain([&settings["boardId"]])
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                })
                .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
                .collect::<Vec<_>>();
            if text(source, "type") == "dependency" {
                targets.push(text(board_json, "id"))
            }
            targets.sort();
            targets.dedup();
            tx.execute("INSERT INTO imported_relationship_columns(board_id,column_id,target_source_board_ids) VALUES($1,$2,$3)",&[&board.as_uuid(),&id,&targets])?;
        }
        let status_keys = if kind == Kind::Status {
            save_status_labels(tx, board, id, source)?
        } else {
            HashMap::new()
        };
        columns.push((source_id, id, kind, status_keys));
        position += 1;
    }
    let column_map: HashMap<_, _> = columns
        .iter()
        .map(|(source, id, kind, keys)| (source.clone(), (*id, *kind, keys.clone())))
        .collect();

    let mut items = Vec::new();
    let mut positions: HashMap<String, i64> = HashMap::new();
    let sources = array(manifest, "items");
    for (index, source) in sources.iter().enumerate() {
        if index % 100 == 0 && !progress("items", index, sources.len()) {
            return Err(rejected("Account import cancelled."));
        }
        let source_id = text(source, "id");
        if source_id.is_empty() {
            continue;
        }
        let parent = source
            .get("parent_item")
            .map(|value| text(value, "id"))
            .unwrap_or_default();
        let group_source = source
            .get("group")
            .map(|value| text(value, "id"))
            .unwrap_or_default();
        let group = group_map
            .get(&group_source)
            .cloned()
            .unwrap_or_else(|| default_group.clone());
        let id = stable(import, "item", &source_id);
        let position = positions.entry(group.clone()).or_insert(0);
        let parent_id = if parent.is_empty() {
            None
        } else {
            Some(stable(import, "item", &parent))
        };
        tx.execute(
            "INSERT INTO board_items(id,board_id,group_id,creation_group_id,created_by,title,
                creation_title,position,parent_item_id,state,source_id,created_at)
             VALUES($1,$2,$3,$3,$4,$5,$5,$6,$7,0,$8,COALESCE($9::text::timestamptz,clock_timestamp()))",
            &[
                &id,
                &board.as_uuid(),
                &group,
                identities
                    .get(&text(source, "creator_id"))
                    .unwrap_or(&actor),
                &text(source, "name").chars().take(255).collect::<String>(),
                position,
                &parent_id,
                &source_id,
                &source["created_at"].as_str(),
            ],
        )?;
        *position += 1;
        items.push((
            source_id,
            ItemId::new(id).ok_or_else(|| rejected("Invalid item identity."))?,
            source,
        ));
    }

    let mut receipt = BoardReceipt {
        board_id: board.as_uuid(),
        groups: group_map.len().max(1) as u32,
        columns: columns.len() as u32,
        items: items.len() as u32,
        ..BoardReceipt::default()
    };
    let mut initial_cells = Vec::new();
    for (_, item, source) in &items {
        for value in array(source, "column_values") {
            let column_source = text(value, "id");
            let Some((column, kind, keys)) = column_map.get(&column_source) else {
                continue;
            };
            if *kind == Kind::Connect {
                let parsed = parse_cell(value);
                for linked in array(&parsed, "linkedPulseIds")
                    .iter()
                    .chain(array(value, "linked_item_ids"))
                {
                    let target = if linked.is_object() {
                        text(linked, "linkedPulseId")
                    } else {
                        linked
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| linked.to_string())
                    };
                    if target.is_empty() || !target.bytes().all(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    let edge = stable(
                        import,
                        "relationship",
                        &format!("{}:{column}:{target}", item.as_uuid()),
                    );
                    tx.execute("INSERT INTO imported_relationship_edges(id,column_id,source_board_id,source_item_id,target_source_item_id)
                        VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&edge,column,&board.as_uuid(),&item.as_uuid(),&target])?;
                }
            }
            let mapped = if *kind == Kind::People {
                let parsed = parse_cell(value);
                let mut people = array(&parsed, "personsAndTeams")
                    .iter()
                    .filter_map(|person| {
                        identities.get(&text(person, "id")).map(|id| {
                            if person["kind"] == "team" {
                                format!("team:{id}")
                            } else {
                                id.to_string()
                            }
                        })
                    })
                    .collect::<Vec<_>>();
                people.sort();
                people.dedup();
                (!people.is_empty())
                    .then(|| CellValue::People(Some(store::PeopleValue::new(people))))
            } else {
                cell_value(*kind, value, value, keys)
            };
            if let Some(value) = mapped {
                // These are the initial field values of unpublished rows. Keep their
                // original revision and avoid replaying tens of thousands of edits.
                let initial = match &value {
                    CellValue::Text(Some(text)) if text.encode_utf16().count() <= 100_000 => {
                        Some(serde_json::json!({"kind":"text","text_value":text}))
                    }
                    CellValue::Number(Some(number)) => store::columns::exact_number(number)
                        .map(|number| serde_json::json!({"kind":"number","number_value":number})),
                    CellValue::Status(Some(key)) if keys.values().any(|v| v == key) => {
                        Some(serde_json::json!({"kind":"status","value":key}))
                    }
                    CellValue::People(Some(people)) => {
                        Some(serde_json::json!({"kind":"people","people":people.people()}))
                    }
                    CellValue::Checkbox(Some(checked)) => {
                        Some(serde_json::json!({"kind":"checkbox","checked_value":checked}))
                    }
                    CellValue::Date(Some(date))
                        if date.time.is_none() && store::columns::valid_date(&date.date) =>
                    {
                        Some(serde_json::json!({"kind":"date","date_value":date.date}))
                    }
                    _ => None,
                };
                if let Some(mut row) = initial {
                    row["item_id"] = serde_json::json!(item.as_uuid());
                    row["column_id"] = serde_json::json!(column);
                    initial_cells.push(row);
                    continue;
                }
                let revision: i64 = tx
                    .query_one(
                        "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
                        &[&board.as_uuid(), &item.as_uuid()],
                    )?
                    .get(0);
                store::columns::save_cell(tx, board, *column, *item, revision, value).map_err(
                    |error| match error {
                        ColumnError::Database(error) => ItemImportError::Database(error),
                        _ => rejected("A workbook cell could not be recreated."),
                    },
                )?;
            }
        }
    }

    for (index, batch) in initial_cells.chunks(1000).enumerate() {
        if !progress("cells", index * 1000, initial_cells.len()) {
            return Err(rejected("Account import cancelled."));
        }
        let data =
            serde_json::to_string(batch).map_err(|_| rejected("Could not read source cells."))?;
        tx.execute("WITH inserted AS (
            INSERT INTO item_cells(board_id,column_id,item_id,kind,value,people,checked_value,date_value,text_value,number_value,revision)
            SELECT $1,c.column_id,c.item_id,c.kind,c.value,c.people,c.checked_value,c.date_value,c.text_value,c.number_value,i.revision
            FROM jsonb_to_recordset($2::text::jsonb) AS c(column_id uuid,item_id uuid,kind text,value text,people text[],checked_value bool,date_value date,text_value text,number_value numeric)
            JOIN board_items i ON i.board_id=$1 AND i.id=c.item_id
            RETURNING board_id,item_id,column_id,revision)
            INSERT INTO item_field_revisions(board_id,item_id,field,revision)
            SELECT board_id,item_id,'cell:'||column_id::text,revision FROM inserted
            ON CONFLICT(item_id,field) DO UPDATE SET revision=EXCLUDED.revision",&[&board.as_uuid(),&data])?;
    }
    drop(initial_cells);
    // Keep the source IDs immutable. A source author must never inherit the
    // importing Admin's privileges or become a local sign-in by name matching.
    let item_ids: HashMap<_, _> = items
        .iter()
        .map(|(key, id, _)| (key.as_str(), id.as_uuid()))
        .collect();
    let mut posts = Vec::new();
    let mut post_files = Vec::new();
    for update in array(manifest, "boardUpdates") {
        let Some(item) = item_ids.get(text(update, "item_id").as_str()) else {
            continue;
        };
        let root = text(update, "id");
        if root.is_empty() {
            continue;
        }
        for (parent, post) in std::iter::once((None, update)).chain(
            array(update, "replies")
                .iter()
                .map(|r| (Some(stable(import, "post", &root)), r)),
        ) {
            let key = text(post, "id");
            if key.is_empty() {
                continue;
            }
            let mut body = text(post, "text_body");
            if body.trim().is_empty() {
                body = array(post, "assets")
                    .iter()
                    .map(|file| text(file, "name"))
                    .collect::<Vec<_>>()
                    .join(", ");
                if body.trim().is_empty() {
                    body = "Update".into()
                }
            }
            for file in array(post, "assets") {
                post_files.push((item, stable(import, "post", &key), file));
            }
            posts.push(serde_json::json!({
                "id":stable(import,"post",&key),"item_id":item,"parent_id":parent,
                "author_id":identities.get(&text(post,"creator_id")).copied().unwrap_or_else(||stable(import,"author",&text(post,"creator_id"))),
                "body":body,"source_id":key,"author_name":post["creator_id"],"likes":post["likes"],
                "created_at":post["created_at"],"updated_at":post["updated_at"]
            }));
        }
    }
    for (index, batch) in posts.chunks(500).enumerate() {
        if !progress("updates and replies", index * 500, posts.len()) {
            return Err(rejected("Account import cancelled."));
        }
        let data = serde_json::to_string(batch)
            .map_err(|_| rejected("Unable to read source conversations."))?;
        receipt.posts+=tx.execute(
            "INSERT INTO item_updates(id,board_id,item_id,parent_id,author_id,body,source_id,created_at,updated_at)
             SELECT id,$1,item_id,parent_id,author_id,body,source_id,COALESCE(created_at,now()),COALESCE(updated_at,created_at,now())
             FROM jsonb_to_recordset($2::text::jsonb) AS p(id uuid,item_id uuid,parent_id uuid,author_id uuid,body text,source_id text,created_at timestamptz,updated_at timestamptz)
             ON CONFLICT (id) DO NOTHING",&[&board.as_uuid(),&data])? as u32;
        tx.execute(
            "INSERT INTO account_import_posts(update_id,author_name,original_likes)
                    SELECT id,author_name,likes FROM jsonb_to_recordset($1::text::jsonb)
                    AS p(id uuid,author_name text,likes bigint)",
            &[&data],
        )?;
    }

    let file_count = post_files.len()
        + items
            .iter()
            .map(|(_, _, source)| array(source, "assets").len())
            .sum::<usize>();
    let mut processed = 0;
    for (item, post, asset) in post_files {
        if !progress("attachments", processed, file_count) {
            return Err(rejected("Account import cancelled."));
        }
        processed += 1;
        let id = text(asset, "id");
        let file = stable(import, "attachment", &format!("{post}:{id}"));
        let Some(content) = original(&id)? else {
            continue;
        };
        if content.is_empty() || content.len() as u64 > boardcraft_core::MAXIMUM_FILE_BYTES {
            continue;
        }
        let name = text(asset, "name").chars().take(240).collect::<String>();
        receipt.files+=tx.execute("INSERT INTO column_files(id,board_id,item_id,post_id,owner_id,name,size,content_type,content,created_at)
            SELECT $1,$2,$3,$4,author_id,$5,$6,$7,$8,created_at FROM item_updates WHERE id=$4 ON CONFLICT(id) DO NOTHING",
            &[&file,&board.as_uuid(),item,&post,&name,&(content.len() as i64),&super::files::content_type(&content),&content])? as u32;
    }
    // Preserve original files in a Files column when the account archive contains them.
    for (_, item, source) in &items {
        for asset in array(source, "assets") {
            if !progress("attachments", processed, file_count) {
                return Err(rejected("Account import cancelled."));
            }
            processed += 1;
            let Some(&(column, Kind::Files, _)) = column_map.get(&text(asset, "column")) else {
                continue;
            };
            let id = text(asset, "id");
            let file = stable(
                import,
                "file",
                &format!("{}:{column}:{id}", text(source, "id")),
            );
            let Some(content) = original(&id)? else {
                continue;
            };
            let name = text(asset, "name");
            if content.is_empty()
                || content.len() as u64 > boardcraft_core::MAXIMUM_FILE_BYTES
                || name.is_empty()
            {
                continue;
            }
            receipt.files += tx.execute(
                "INSERT INTO column_files(id,board_id,item_id,column_id,original_column_id,
                    owner_id,name,content,content_type,size,created_at)
                 VALUES($1,$2,$3,$4,$4,$5,$6,$7,$9,$8,clock_timestamp())
                 ON CONFLICT(id) DO NOTHING",
                &[
                    &file,
                    &board.as_uuid(),
                    &item.as_uuid(),
                    &column,
                    &actor,
                    &name.chars().take(240).collect::<String>(),
                    &content,
                    &(content.len() as i64),
                    &super::files::content_type(&content),
                ],
            )? as u32;
        }
    }

    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(receipt)
}

pub fn resolve_connections(
    tx: &mut Transaction<'_>,
    source: Uuid,
    target: Uuid,
    selected: Option<(Uuid, i64, bool)>,
) -> Result<(i32, i32, i32, i32), ItemImportError> {
    tx.query(
        "SELECT id FROM boards WHERE id IN ($1,$2) ORDER BY id FOR UPDATE",
        &[&source, &target],
    )?;
    let schema:String=tx.query_opt("SELECT source_board_id FROM board_item_imports WHERE board_id=$1 AND format=1 AND state=5 AND source_board_id IS NOT NULL ORDER BY created_at DESC LIMIT 1",&[&target])?.ok_or(ItemImportError::Missing)?.get(0);
    let wanted = selected.map(|s| s.0);
    let columns=tx.query("SELECT c.id,c.revision,c.kind,c.connected_board_ids FROM imported_relationship_columns r
        JOIN board_columns c ON c.id=r.column_id WHERE r.board_id=$1 AND $2=ANY(r.target_source_board_ids)
        AND c.state=0 AND ($3::uuid IS NULL OR c.id=$3) ORDER BY c.id FOR UPDATE OF c",&[&source,&schema,&wanted])?;
    if columns.is_empty() {
        return Err(rejected("Choose a matching imported board."));
    }
    let mut restored = 0;
    let mut preserved = 0;
    let mut linked = 0;
    let mut unresolved = 0;
    for row in columns {
        let col: Uuid = row.get(0);
        if selected.is_some_and(|(_, rev, _)| rev != row.get::<_, i64>(1)) {
            return Err(ItemImportError::Conflict(
                "Review the changed column.".into(),
            ));
        }
        let mut targets: Vec<Uuid> = row.get(3);
        if !matches!(row.get::<_, &str>(2), "text" | "connect_boards") {
            return Err(rejected(
                "The imported column was converted to a different type.",
            ));
        }
        if !targets.contains(&target) {
            if targets.len() >= 50 {
                return Err(rejected("Too many connected boards."));
            }
            targets.push(target);
            tx.execute("UPDATE board_columns SET kind='connect_boards',connected_board_ids=$2,revision=revision+1 WHERE id=$1",&[&col,&targets])?;
        }
        tx.execute("WITH matches AS (SELECT e.id,array_agg(t.id ORDER BY t.id) FILTER (WHERE t.id IS NOT NULL) AS ids
            FROM imported_relationship_edges e LEFT JOIN board_items t ON t.board_id=$2 AND t.source_id=e.target_source_item_id AND t.state=0
            WHERE e.column_id=$1 GROUP BY e.id)
            UPDATE imported_relationship_edges e SET
            resolution=CASE WHEN cardinality(m.ids)>1 THEN 'AmbiguousTarget' WHEN m.ids IS NULL THEN 'MissingTarget' ELSE 'Resolved' END,
            target_board_id=CASE WHEN cardinality(m.ids)=1 THEN $2 END,
            target_item_id=CASE WHEN cardinality(m.ids)=1 THEN m.ids[1] END
            FROM matches m WHERE m.id=e.id AND (e.target_board_id IS NULL OR e.target_board_id=$2)",&[&col,&target])?;
        for cell in tx.query("SELECT i.id,EXISTS(SELECT FROM item_connection_overrides o WHERE o.column_id=$1 AND o.item_id=i.id)
            FROM board_items i WHERE i.board_id=$2 AND i.state=0 AND EXISTS(SELECT FROM imported_relationship_edges e
            WHERE e.column_id=$1 AND e.source_item_id=i.id AND e.target_item_id IS NOT NULL)
            ORDER BY i.id FOR UPDATE",&[&col,&source])?{
            let item:Uuid=cell.get(0);
            if cell.get::<_,bool>(1){
                if !selected.is_some_and(|s|s.2){preserved+=1;continue}
                tx.execute("DELETE FROM item_connection_overrides WHERE column_id=$1 AND item_id=$2",&[&col,&item])?;
                restored+=1;
            }
            let deleted=tx.execute("DELETE FROM item_connections c WHERE c.column_id=$1 AND c.item_id=$2 AND NOT EXISTS(SELECT FROM imported_relationship_edges e WHERE e.column_id=$1 AND e.source_item_id=$2 AND e.target_item_id=c.target_item_id)",&[&col,&item])?;
            let added=tx.execute("INSERT INTO item_connections(board_id,column_id,item_id,target_item_id)
              SELECT source_board_id,column_id,source_item_id,target_item_id FROM imported_relationship_edges WHERE column_id=$1 AND source_item_id=$2 AND target_item_id IS NOT NULL ON CONFLICT DO NOTHING",&[&col,&item])?;
            if deleted+added>0 {tx.execute("UPDATE board_items SET revision=revision+1 WHERE id=$1",&[&item])?;}
        }
        let counts=tx.query_one("SELECT count(*) FILTER(WHERE resolution='Resolved')::int,count(*) FILTER(WHERE resolution<>'Resolved')::int FROM imported_relationship_edges WHERE column_id=$1",&[&col])?;
        linked += counts.get::<_, i32>(0);
        unresolved += counts.get::<_, i32>(1);
    }
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&source],
    )?;
    Ok((linked, unresolved, restored, preserved))
}
