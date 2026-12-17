use super::*;
use std::collections::HashMap;

pub(super) fn read(
    tx: &mut Transaction<'_>,
    account: Uuid,
    mut input: GlobalSearchInput,
) -> Result<(Vec<u8>, usize), u16> {
    if input.mode != SearchMode::Classic
        || input.types != [SearchResultKind::Item]
        || !matches!(
            input.relation,
            SearchRelation::Any | SearchRelation::AssignedToMe
        )
    {
        return Err(422);
    }
    input.offset = 0;
    input.limit = 100;
    let mut sheets = Vec::<(String, Vec<Vec<String>>)>::new();
    let mut indices = HashMap::new();
    let mut rows = 0;
    loop {
        let page = query::read(tx, account, &input)?;
        if page.total_count > 50_000 {
            return Err(422);
        }
        for table in tables::read(tx, account, &page.results)? {
            let columns: Vec<_> = table
                .columns
                .iter()
                .filter(|c| c.legacy_field.as_deref() != Some("name"))
                .collect();
            let index = *indices.entry(table.board_id).or_insert_with(|| {
                let name = sheet_name(&table.board_name, &sheets);
                let mut headers = vec![
                    "Workspace".to_owned(),
                    "Board".into(),
                    "Group".into(),
                    "Item".into(),
                    "Subitem".into(),
                    "Item link".into(),
                ];
                headers.extend(columns.iter().map(|c| c.title.clone()));
                sheets.push((name, vec![headers]));
                sheets.len() - 1
            });
            if sheets.len() > 200 {
                return Err(422);
            }
            let cells: HashMap<_, _> = table
                .cells
                .iter()
                .map(|c| ((c.item_id, c.column_id), &c.value))
                .collect();
            for item in &table.items {
                let result = page
                    .results
                    .iter()
                    .find(|r| r.item_id == Some(item.id) && r.board_id == Some(table.board_id))
                    .ok_or(503u16)?;
                let mut row = vec![
                    result.workspace_name.clone().unwrap_or_default(),
                    table.board_name.clone(),
                    result.group_name.clone().unwrap_or_default(),
                    item.title.clone(),
                    if result.is_subitem {
                        "Yes".into()
                    } else {
                        String::new()
                    },
                    result.href.clone(),
                ];
                row.extend(columns.iter().map(|column| {
                    cell_text(&table, column, cells.get(&(item.id, column.id)).copied())
                }));
                sheets[index].1.push(row);
                rows += 1;
            }
        }
        if !page.has_more {
            break;
        }
        if page.results.is_empty() {
            return Err(503);
        }
        input.offset += page.results.len();
    }
    if sheets.is_empty() {
        sheets.push((
            "Search results".into(),
            vec![vec!["No matching items".into()]],
        ))
    }
    Ok((
        boardcraft_board::history::search_workbook(&sheets).map_err(|_| 503u16)?,
        rows,
    ))
}

fn sheet_name(name: &str, sheets: &[(String, Vec<Vec<String>>)]) -> String {
    let cleaned = name.replace(|c: char| c.is_control() || "[]:*?/\\'".contains(c), " ");
    let base = if cleaned.trim().is_empty() {
        "Board"
    } else {
        cleaned.trim()
    };
    for n in 1.. {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let mut remaining = 31 - suffix.len();
        let mut name: String = base
            .chars()
            .take_while(|c| {
                if c.len_utf16() > remaining {
                    false
                } else {
                    remaining -= c.len_utf16();
                    true
                }
            })
            .collect();
        name.push_str(&suffix);
        if !sheets
            .iter()
            .any(|(existing, _)| existing.to_lowercase() == name.to_lowercase())
        {
            return name;
        }
    }
    unreachable!()
}

fn cell_text(table: &SearchBoardTable, column: &BoardColumn, value: Option<&CellValue>) -> String {
    use CellValue::*;
    if column.kind == ColumnKind::Status {
        let key = match value {
            Some(Status(Some(k))) => k.as_str(),
            _ => "empty",
        };
        return table
            .labels
            .iter()
            .find(|l| l.column_id == column.id)
            .and_then(|l| l.choices.iter().find(|c| c.key == key))
            .map(|c| c.label.clone())
            .unwrap_or_default();
    }
    let Some(value) = value else {
        return String::new();
    };
    match value {
        Text(Some(s)) | LongText(Some(s)) | Number(Some(s)) | Rating(Some(s))
        | ColorPicker(Some(s)) | Hour(Some(s)) | WorldClock(Some(s)) | Week(Some(s))
        | ExtractInfo(Some(s)) | ItemId(s) | AutoNumber(s) | Button(s) => s.clone(),
        Date(Some(d)) => format!("{} {}", d.date, d.time.as_deref().unwrap_or(""))
            .trim()
            .into(),
        Link(Some(v)) => v.url().into(),
        Email(Some(v)) => v.address().into(),
        Phone(Some(v)) => v.number().into(),
        Country(Some(v)) => v.name().into(),
        Location(Some(v)) => v.address().into(),
        Timeline(Some(v)) => format!("{} - {}", v.start(), v.end()),
        Doc(Some(v)) => v.title().into(),
        Checkbox(Some(v)) => if *v { "Yes" } else { "No" }.into(),
        Formula(v) => v
            .error
            .clone()
            .or_else(|| v.number_text.clone())
            .unwrap_or_default(),
        People(Some(v)) => v
            .people()
            .iter()
            .map(|id| {
                table
                    .people
                    .iter()
                    .find(|p| p.id == *id)
                    .map_or(id.as_str(), |p| p.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(", "),
        Dropdown(Some(v)) => v
            .label_ids()
            .iter()
            .map(|id| {
                column
                    .labels
                    .iter()
                    .find(|p| p.id == *id)
                    .map_or(id.as_str(), |p| p.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(", "),
        Tags(Some(v)) => v.tags().join(", "),
        Files(1) => "1 file".into(),
        Files(n) if *n > 1 => format!("{n} files"),
        ConnectBoards(c) | Dependency(c) => c
            .links
            .iter()
            .filter(|l| l.available)
            .map(|l| l.item_name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        CreationLog(v) | LastUpdated(v) => format!("{} {}", v.actor_name, v.at),
        ProgressTracking(v) => format!("{v}%"),
        _ => String::new(),
    }
}
