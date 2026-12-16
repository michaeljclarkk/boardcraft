use super::*;
use crate::column_cells;
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue as C, ColumnKind as K, CountryValue, DateValue, DropdownValue,
    EmailValue, LinkValue, LocationValue, PeopleValue, PhoneValue, TagsValue, TimelineValue,
};
use std::collections::HashSet;

#[derive(GraphQLObject)]
pub(super) struct MondayColumn {
    id: ID,
    title: String,
    #[graphql(name = "type")]
    kind: String,
    description: Option<String>,
}
#[derive(juniper::GraphQLInterface)]
#[graphql(for=[SimpleColumnValue,BoardRelationValue],context=Context)]
pub(super) struct ColumnValue {
    id: ID,
    column: MondayColumn,
    text: Option<String>,
    value: Option<Json>,
}
#[derive(GraphQLObject)]
#[graphql(impl=ColumnValueValue,context=Context)]
pub(super) struct SimpleColumnValue {
    id: ID,
    column: MondayColumn,
    text: Option<String>,
    value: Option<Json>,
}
#[derive(GraphQLObject)]
#[graphql(impl=ColumnValueValue,context=Context,rename_all="none")]
pub(super) struct BoardRelationValue {
    id: ID,
    column: MondayColumn,
    text: Option<String>,
    value: Option<Json>,
    display_value: String,
    linked_item_ids: Vec<ID>,
    linked_items: Vec<ApiItem>,
}

fn source_keys(
    tx: &mut Transaction<'_>,
    board: BoardId,
) -> FieldResult<std::collections::HashMap<Uuid, String>> {
    Ok(tx.query("SELECT id,monday_source_key FROM board_columns WHERE board_id=$1 AND state=0 AND monday_source_key IS NOT NULL", &[&board.as_uuid()]).map_err(db_error)?.into_iter().map(|r| (r.get(0), r.get(1))).collect())
}
fn key(col: &BoardColumn, sources: &std::collections::HashMap<Uuid, String>) -> String {
    if col.legacy_field.as_deref() == Some("name") {
        "name".into()
    } else {
        sources
            .get(&col.id)
            .cloned()
            .unwrap_or_else(|| col.id.to_string())
    }
}
fn kind(col: &BoardColumn) -> String {
    if col.is_imported_connection {
        return "board_relation".into();
    }
    if col.legacy_field.as_deref() == Some("name") {
        return "name".into();
    }
    match col.kind {
        K::Files => "file",
        K::Number => "numbers",
        K::ConnectBoards => "board_relation",
        K::ProgressTracking => "progress",
        K::ExtractInfo => "text",
        _ => {
            return serde_json::to_value(col.kind)
                .unwrap_or_default()
                .as_str()
                .unwrap_or_default()
                .to_owned();
        }
    }
    .into()
}
fn convert_time(
    tx: &mut Transaction<'_>,
    date: &str,
    time: &str,
    inbound: bool,
) -> FieldResult<(String, String)> {
    let bad = || invalid("Use a valid date and HH:mm:ss time.");
    if date.len() != 10
        || time.len() != 8
        || !date.is_ascii()
        || !time.is_ascii()
        || !time.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 2 | 5) {
                b == b':'
            } else {
                b.is_ascii_digit()
            }
        })
        || !date.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return Err(bad());
    }
    let (from, to) = if inbound {
        ("UTC", "Australia/Brisbane")
    } else {
        ("Australia/Brisbane", "UTC")
    };
    let r = tx.query_one("SELECT to_char(t,'YYYY-MM-DD'),to_char(t,'HH24:MI:SS'),to_char(t AT TIME ZONE $3 AT TIME ZONE $2,'YYYY-MM-DD HH24:MI:SS') FROM (SELECT $1::text::timestamp AT TIME ZONE $2 AT TIME ZONE $3 AS t) converted", &[&format!("{date} {time}"), &from, &to]).map_err(|_| bad())?;
    if r.get::<_, String>(2) != format!("{date} {time}") {
        return Err(bad());
    }
    Ok((r.get(0), r.get(1)))
}
pub(super) fn read(
    c: &Context,
    i: &ApiItem,
    filter: Option<Vec<ID>>,
) -> FieldResult<Vec<ColumnValueValue>> {
    if filter.as_ref().is_some_and(|f| f.len() > 100) {
        return Err(invalid("Request up to 100 columns."));
    }
    c.transaction(|tx, a| {
        let board = authorize(tx, a, i.board, access::Operation::SelectedRead)?;
        let id = ItemId::new(i.native).ok_or_else(missing)?;
        let table = column_cells::read_table(tx, board, a.id, a.role == Role::Owner, Some(id)).map_err(host_error)?;
        let mut result = Vec::new();
        let sources = source_keys(tx, board)?;
        for col in table.columns {
            let key = key(&col, &sources);
            if filter.as_ref().is_some_and(|f| !f.iter().any(|v| &**v == key.as_str())) {
                continue;
            }
            let column = MondayColumn { id: ID::new(&key), title: col.title.clone(), kind: kind(&col), description: None };
            let value = table.cells.iter().find(|cell| cell.column_id == col.id && cell.item_id == i.native).map(|cell| &cell.value);
            if column.kind == "board_relation" {
                let mut linked = vec![];
                if let Some(C::ConnectBoards(cell)) = value {
                    if cell.has_more {
                        return Err(invalid("Read this relationship through the native paging API."));
                    }
                    for link in cell.links.iter().filter(|l| l.available) {
                        let linked_board = BoardId::new(link.board_id).ok_or_else(missing)?;
                        match access::authorize(tx, a, linked_board, access::Operation::SelectedRead) {
                            Err(403) => continue,
                            Err(status) => return Err(failed(status)),
                            Ok(_) => {}
                        }
                        let target = mutations::load(tx, link.item_id)?;
                        if target.board == link.board_id {
                            linked.push(target)
                        }
                    }
                }
                result.push(
                    BoardRelationValue {
                        id: column.id.clone(),
                        column,
                        text: None,
                        value: None,
                        display_value: linked.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", "),
                        linked_item_ids: linked.iter().map(|x| x.id.clone()).collect(),
                        linked_items: linked,
                    }
                    .into(),
                );
                continue;
            }
            let mut text = value.and_then(C::content).map(str::to_owned);
            let mut data = Value::Null;
            if column.kind == "name" {
                text = Some(i.name.clone());
                data = json!(i.name)
            } else if let Some(value) = value {
                match value {
                    C::Text(_) | C::ExtractInfo(_) | C::Number(_) | C::WorldClock(_) | C::ColorPicker(_) => data = json!(text),
                    C::LongText(Some(t)) => data = json!({"text":t}),
                    C::Rating(Some(n)) => data = json!({"rating":n.parse::<f64>().ok()}),
                    C::Checkbox(v) => {
                        text = Some(if *v == Some(true) { "v" } else { "" }.into());
                        if let Some(b) = v {
                            data = json!({"checked":b.to_string()})
                        }
                    }
                    C::Status(Some(key)) => {
                        text = boardcraft_board::columns::read_status_labels(tx, board, col.id).map_err(|_| missing())?.into_iter().find(|l| l.key == *key).map(|l| l.label);
                        if let Some(label) = &text {
                            let source = tx.query_one("SELECT COALESCE(monday_source_index,key) FROM status_labels WHERE column_id=$1 AND key=$2", &[&col.id, key]).map_err(db_error)?.get::<_, String>(0);
                            data = if let Ok(index) = source.parse::<i32>() { json!({"index":index}) } else { json!({"label":label}) }
                        }
                    }
                    C::Dropdown(Some(v)) => {
                        text = Some(v.label_ids().iter().filter_map(|id| col.labels.iter().find(|l| l.id == *id).map(|l| l.name.as_str())).collect::<Vec<_>>().join(", "));
                        data = json!({"ids":v.label_ids()})
                    }
                    C::Tags(Some(v)) => text = Some(v.tags().join(", ")),
                    C::People(Some(v)) => {
                        let mut names = vec![];
                        let mut people = vec![];
                        for id in v.people() {
                            let native = Uuid::parse_str(id).map_err(|_| invalid("Read team assignments through the native API."))?;
                            let name = tx.query_opt("SELECT username FROM accounts WHERE id=$1", &[&native]).map_err(db_error)?.map(|r| r.get::<_, String>(0)).unwrap_or_else(|| id.clone());
                            names.push(name);
                            people.push(json!({"id":numeric(&external(tx,"user",native)?)?,"kind":"person"}));
                        }
                        text = Some(names.join(", "));
                        data = json!({"personsAndTeams":people})
                    }
                    C::Date(Some(v)) => {
                        data = if let Some(t) = &v.time {
                            let (d, utc) = convert_time(tx, &v.date, t, false)?;
                            text = Some(format!("{} {t}", v.date));
                            json!({"date":d,"time":utc})
                        } else {
                            json!({"date":v.date})
                        }
                    }
                    C::Link(Some(v)) => {
                        text = Some(v.label().filter(|s| !s.is_empty()).unwrap_or(v.url()).into());
                        data = json!({"url":v.url(),"text":v.label()})
                    }
                    C::Email(Some(v)) => {
                        text = Some(v.label().unwrap_or(v.address()).into());
                        data = json!({"email":v.address(),"text":text})
                    }
                    C::Phone(Some(v)) => data = json!({"phone":v.number(),"countryShortName":v.country()}),
                    C::Location(Some(v)) => data = json!({"lat":v.latitude(),"lng":v.longitude(),"address":v.address()}),
                    C::Country(Some(v)) => {
                        text = Some(v.name().into());
                        data = json!({"countryCode":v.code(),"countryName":v.name()})
                    }
                    C::Hour(Some(v)) => {
                        if let Some((h, m)) = v.split_once(':') {
                            data = json!({"hour":h.parse::<u8>().ok(),"minute":m.parse::<u8>().ok()})
                        }
                    }
                    C::Week(Some(v)) => {
                        let end: String = tx.query_one("SELECT to_char($1::text::date+6,'YYYY-MM-DD')", &[v]).map_err(db_error)?.get(0);
                        data = json!({"week":{"startDate":v,"endDate":end}})
                    }
                    C::Timeline(Some(v)) => {
                        text = Some(format!("{} - {}", v.start(), v.end()));
                        data = json!({"from":v.start(),"to":v.end()})
                    }
                    C::Doc(Some(v)) => data = json!({"title":v.title(),"body":v.html(),"url":format!("/web/boards/{}/pulses/{}/documents/{key}",i.board,i.native)}),
                    C::Vote(v) => text = Some(v.as_ref().map_or(0, |v| v.voters().len()).to_string()),
                    C::CreationLog(v) => text = Some(v.at.clone()),
                    C::LastUpdated(v) => {
                        text = Some(v.at.clone());
                        data = json!({"updated_at":v.at,"actor":v.actor_name})
                    }
                    C::TimeTracking(v) => {
                        text = Some(v.completed_seconds.to_string());
                        data = json!({"duration":v.completed_seconds})
                    }
                    C::ProgressTracking(v) => {
                        text = Some(v.to_string());
                        data = json!(text)
                    }
                    C::Formula(v) => {
                        if let Some(e) = &v.error {
                            text = Some(format!("Formula error: {e}"))
                        } else {
                            data = json!(text)
                        }
                    }
                    C::Files(n) if *n > 0 => {
                        if *n > 100 {
                            return Err(invalid("Read more than 100 files through the native paging API."));
                        }
                        let mut names = vec![];
                        let mut files = vec![];
                        loop {
                            let page = store::read_files(tx, board, col.id, id, files.len() as u32).map_err(|_| missing())?;
                            for f in page.files {
                                names.push(f.name.clone());
                                files.push(json!({"assetId":numeric(&external(tx,"asset",f.id)?)?,"name":f.name,"isImage":f.content_type.starts_with("image/"),"url":format!("/web/api/navigation/files/{}/{}/{}/{}",i.board,col.id,i.native,f.id)}))
                            }
                            if !page.has_more {
                                break;
                            }
                        }
                        text = Some(names.join(", "));
                        data = json!({"files":files})
                    }
                    _ => {}
                }
            }
            result.push(SimpleColumnValue { id: column.id.clone(), column, text, value: (!data.is_null()).then(|| Json(data.to_string())) }.into());
        }
        Ok(result)
    })
}
mod input;
pub(super) use input::{parse, write};
