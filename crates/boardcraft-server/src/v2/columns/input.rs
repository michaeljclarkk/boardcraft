use super::*;
use serde::de::{Deserializer, MapAccess, Visitor};

pub(crate) fn parse(raw: &str, creating: bool) -> FieldResult<Vec<(String, Value)>> {
    struct Entries;
    impl<'de> Visitor<'de> for Entries {
        type Value = Vec<(String, Value)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("column values")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut fields = vec![];
            let mut ids = HashSet::new();
            while let Some((key, value)) = map.next_entry::<String, Value>()? {
                if fields.len() >= 100 || !ids.insert(key.clone()) {
                    return Err(serde::de::Error::custom(
                        "Supply up to 100 distinct column IDs.",
                    ));
                }
                fields.push((key, value));
            }
            Ok(fields)
        }
    }
    let mut input = serde_json::Deserializer::from_str(raw);
    let fields = (&mut input)
        .deserialize_map(Entries)
        .map_err(|_| invalid("Supply a JSON object with up to 100 distinct column IDs."))?;
    if input.end().is_err() || (!creating && fields.is_empty()) {
        return Err(invalid("Supply one column values object."));
    }
    Ok(fields)
}
fn rename_failure(error: boardcraft_board::history::RenameError) -> FieldError {
    match error {
        boardcraft_board::history::RenameError::Rejected(
            boardcraft_board::RenameError::MissingItem(_),
        ) => failed(404),
        boardcraft_board::history::RenameError::Rejected(_) => failed(422),
        boardcraft_board::history::RenameError::Conflict { .. } => failed(409),
        boardcraft_board::history::RenameError::AutomationRejected(message) => {
            log::warn!("automation rejected: {message}");
            failed(422)
        }
        boardcraft_board::history::RenameError::Database(error) => {
            log::error!("rename automation or storage sqlstate={:?}", error.code());
            failed(500)
        }
    }
}
pub(crate) fn write(
    tx: &mut Transaction<'_>,
    a: &Account,
    b: BoardId,
    id: ItemId,
    entries: Vec<(String, Value)>,
    creating: bool,
) -> FieldResult<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let actor_name = crate::history_actor_name(tx, a.id).map_err(failed)?;
    let table = column_cells::read_table(tx, b, a.id, a.role == Role::Owner, Some(id))
        .map_err(host_error)?;
    let mut changed = HashSet::new();
    let sources = source_keys(tx, b)?;
    for (column, value) in entries {
        let rev = store::current_item(tx, b, id)
            .map_err(|e| failed(crate::name_status(e)))?
            .revision;
        let col = table
            .columns
            .iter()
            .find(|col| key(col, &sources) == column || col.id.to_string() == column);
        if column == "name" || col.is_some_and(|c| c.legacy_field.as_deref() == Some("name")) {
            if !changed.insert(Uuid::nil()) {
                return Err(invalid("Supply the item name once."));
            }
            let title = field(&value, "text")?;
            let automation_mode = if creating {
                boardcraft_board::history::RenameAutomation::Skip
            } else {
                boardcraft_board::history::RenameAutomation::Apply
            };
            boardcraft_board::history::rename_item(
                tx,
                b,
                id,
                rev,
                &title,
                a.id,
                &actor_name,
                automation_mode,
            )
            .map_err(rename_failure)?;
            continue;
        }
        let col = col.ok_or_else(missing)?;
        if !changed.insert(col.id) {
            return Err(invalid("Supply each column only once."));
        }
        let input = decode(tx, b, col, &value)?;
        let value = column_cells::authorize_value(
            tx,
            b,
            col.id,
            id,
            a.role,
            column_cells::to_value(input).map_err(host_error)?,
        )
        .map_err(host_error)?;
        let mode = if creating {
            boardcraft_board::history::CellSaveMode::Create { history: false }
        } else {
            boardcraft_board::history::CellSaveMode::Apply
        };
        boardcraft_board::history::save_cell(
            tx,
            b,
            col.id,
            id,
            rev,
            value,
            a.id,
            &actor_name,
            mode,
        )
        .map_err(cell_save_failure)?;
    }
    Ok(())
}
fn cell_save_failure(error: boardcraft_board::history::CellSaveError) -> FieldError {
    match error {
        boardcraft_board::history::CellSaveError::Cell(error) => {
            host_error(column_cells::error(error))
        }
        boardcraft_board::history::CellSaveError::AutomationRejected(_) => failed(422),
        boardcraft_board::history::CellSaveError::Database(_) => failed(503),
    }
}
fn bad() -> FieldError {
    invalid("The value does not match the column type.")
}
fn scalar(v: &Value) -> FieldResult<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        _ => Err(bad()),
    }
}
fn field(v: &Value, k: &str) -> FieldResult<String> {
    v.as_str()
        .or_else(|| v.get(k)?.as_str())
        .map(str::to_owned)
        .ok_or_else(bad)
}
fn list(v: &Value, k: &str) -> FieldResult<Vec<String>> {
    if let Some(s) = v.as_str() {
        return Ok(s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect());
    }
    v.get(k)
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .map(scalar)
        .collect()
}
fn decode(tx: &mut Transaction<'_>, b: BoardId, col: &BoardColumn, v: &Value) -> FieldResult<C> {
    let clear =
        v.is_null() || v.as_str() == Some("") || v.as_object().is_some_and(|o| o.is_empty());
    let allowed: &[&str] = match col.kind {
        K::Text | K::LongText | K::ExtractInfo => &["text"],
        K::Status => &["label", "index"],
        K::Dropdown => &["labels", "ids"],
        K::People => &["personsAndTeams"],
        K::Date => &["date", "time"],
        K::Email => &["email", "text"],
        K::Link => &["url", "text"],
        K::Phone => &["phone", "countryShortName"],
        K::Location => &["lat", "lng", "address"],
        K::Country => &["countryCode", "countryName"],
        K::Checkbox => &["checked"],
        K::Hour => &["hour", "minute"],
        K::Timeline => &["from", "to"],
        K::Rating => &["rating"],
        _ => &[],
    };
    if v.as_object()
        .is_some_and(|o| o.keys().any(|k| !allowed.contains(&k.as_str())))
    {
        return Err(bad());
    }
    let string = || v.as_str().map(str::to_owned).ok_or_else(bad);
    let pair = |k: &str, label: &str| -> FieldResult<(String, Option<String>)> {
        if let Some(s) = v.as_str() {
            let mut p = s.splitn(2, ' ');
            return Ok((
                p.next().unwrap_or_default().into(),
                p.next()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned),
            ));
        }
        let text = v
            .get(label)
            .filter(|val| !val.is_null())
            .map(|s| s.as_str().map(str::to_owned).ok_or_else(bad))
            .transpose()?;
        Ok((field(v, k)?, text))
    };
    macro_rules! cell {
        ($kind:ident,$expr:expr) => {
            C::$kind(if clear { None } else { Some($expr) })
        };
    }
    Ok(match col.kind {
        K::Text => cell!(Text, field(v, "text")?),
        K::ExtractInfo => cell!(ExtractInfo, field(v, "text")?),
        K::LongText => cell!(LongText, field(v, "text")?),
        K::Number => cell!(
            Number,
            if v.is_number() || v.is_string() {
                scalar(v)?
            } else {
                return Err(bad());
            }
        ),
        K::ColorPicker => cell!(ColorPicker, string()?),
        K::WorldClock => cell!(WorldClock, string()?),
        K::Week => cell!(Week, string()?),
        K::Rating => cell!(
            Rating,
            if v.is_string() {
                string()?
            } else {
                scalar(&v["rating"])?
            }
        ),
        K::Checkbox => cell!(
            Checkbox,
            match scalar(v.get("checked").unwrap_or(v))?.as_str() {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return Err(bad()),
            }
        ),
        K::Hour => cell!(
            Hour,
            if v.is_string() {
                string()?
            } else {
                let h = scalar(&v["hour"])?.parse::<u8>().map_err(|_| bad())?;
                let m = scalar(&v["minute"])?.parse::<u8>().map_err(|_| bad())?;
                if h >= 24 || m >= 60 {
                    return Err(bad());
                }
                format!("{h:02}:{m:02}")
            }
        ),
        K::Email => cell!(Email, {
            let (email, label) = pair("email", "text")?;
            EmailValue::new(email, label)
        }),
        K::Link => cell!(Link, {
            let (url, label) = pair("url", "text")?;
            LinkValue::new(url, label)
        }),
        K::Phone => cell!(Phone, {
            let (phone, country) = pair("phone", "countryShortName")?;
            PhoneValue::new(phone, country.map(|c| c.to_ascii_uppercase()))
        }),
        K::Timeline => cell!(Timeline, {
            if !v.is_object() {
                return Err(bad());
            }
            TimelineValue::new(field(v, "from")?, field(v, "to")?)
        }),
        K::Country => cell!(Country, {
            if !v.is_object() {
                return Err(bad());
            }
            let code = field(v, "countryCode")?.to_ascii_uppercase();
            let name = v["countryName"].as_str().unwrap_or(&code).to_string();
            CountryValue::new(code, name)
        }),
        K::Location => cell!(
            Location,
            LocationValue::new(field(v, "address")?, scalar(&v["lat"])?, scalar(&v["lng"])?)
        ),
        K::Date => cell!(Date, {
            let date = field(v, "date")?;
            let (date, time) = match date.split_once(' ') {
                Some((d, t)) if v.is_string() => (d, Some(t)),
                _ => {
                    if !v["time"].is_null() && !v["time"].is_string() {
                        return Err(bad());
                    }
                    (date.as_str(), v["time"].as_str().filter(|s| !s.is_empty()))
                }
            };
            if let Some(t) = time {
                let (d, t) = convert_time(tx, date, t, true)?;
                DateValue::new(d, Some(t))
            } else {
                DateValue::new(date.into(), None)
            }
        }),
        K::Tags => cell!(Tags, TagsValue::new(list(v, "tags")?)),
        K::Status => {
            cell!(Status, {
                let by_index = v.get("index").is_some();
                if by_index && v.get("label").is_some() {
                    return Err(bad());
                }
                let label = if by_index {
                    let n = scalar(&v["index"])?;
                    n.parse::<u32>().map_err(|_| bad())?;
                    tx.query_opt("SELECT key FROM status_labels WHERE column_id=$1 AND monday_source_index=$2", &[&col.id, &n]).map_err(db_error)?.map(|r| r.get::<_, String>(0)).unwrap_or(n)
                } else {
                    field(v, "label")?
                };
                let mut labels = boardcraft_board::columns::read_status_labels(tx, b, col.id)
                    .map_err(|_| missing())?
                    .into_iter()
                    .filter(|l| {
                        l.state == 0
                            && if by_index {
                                l.key == label
                            } else {
                                l.label == label
                            }
                    });
                let selected = labels.next().ok_or_else(bad)?;
                if labels.next().is_some() {
                    return Err(bad());
                }
                selected.key
            })
        }
        K::Dropdown => cell!(Dropdown, {
            let by_id = v.get("ids").is_some();
            if by_id && v.get("labels").is_some() {
                return Err(bad());
            }
            let supplied = list(v, if by_id { "ids" } else { "labels" })?;
            if supplied.len() > 250 {
                return Err(bad());
            }
            let mut selected = vec![];
            for s in supplied {
                let mut options = col
                    .labels
                    .iter()
                    .filter(|l| !l.archived && if by_id { l.id == s } else { l.name == s });
                selected.push(options.next().ok_or_else(bad)?.id.clone());
                if options.next().is_some() {
                    return Err(bad());
                }
            }
            DropdownValue::new(selected)
        }),
        K::People => {
            cell!(People, {
                let ids = if v.is_string() {
                    list(v, "")?
                } else {
                    v["personsAndTeams"]
                        .as_array()
                        .ok_or_else(bad)?
                        .iter()
                        .map(|p| {
                            if p["kind"] == "person" && p.as_object().is_some_and(|o| o.len() == 2)
                            {
                                scalar(&p["id"])
                            } else {
                                Err(bad())
                            }
                        })
                        .collect::<FieldResult<Vec<_>>>()?
                };
                let mut people = vec![];
                for input in ids {
                    let person: Uuid = if input.contains('@') {
                        tx.query_opt("SELECT id FROM accounts WHERE active AND lower(email)=lower($1) FOR SHARE", &[&input]).map_err(db_error)?.ok_or_else(bad)?.get(0)
                    } else {
                        local(tx, "user", &ID::new(input))?
                    };
                    if people.contains(&person.to_string()) {
                        return Err(invalid("A person may only be assigned once."));
                    }
                    people.push(person.to_string());
                }
                PeopleValue::new(people)
            })
        }
        _ => {
            return Err(invalid(
                "This column is read only or needs its dedicated operation.",
            ));
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_column_inputs() {
        assert!(parse(r#"{"a":"one","a":"two"}"#, false).is_err());
        assert!(parse("{}", false).is_err());
        assert!(parse("{}", true).unwrap().is_empty());
        assert_eq!(
            parse(r#"{"x":{"text":"ok"},"n":4}"#, false).unwrap().len(),
            2
        );
    }
}
