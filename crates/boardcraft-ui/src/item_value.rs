//! One field-display rule for linked items, the item screen and search results.
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue, ColumnKind, ConnectionPreview, StatusChoice, UserDateFormat,
};

pub(crate) fn status<'a>(
    data: &'a ConnectionPreview,
    column: &BoardColumn,
) -> Option<&'a StatusChoice> {
    let cell = data
        .columns
        .cells
        .iter()
        .find(|cell| cell.item_id == data.item_id && cell.column_id == column.id);
    let key = match cell.map(|cell| &cell.value) {
        Some(CellValue::Status(Some(value))) => value.as_str(),
        _ => "empty",
    };
    data.status_labels
        .iter()
        .find(|labels| labels.column_id == column.id)
        .and_then(|labels| labels.choices.iter().find(|choice| choice.key == key))
}

/// Reference previewValue semantics, applied to the current typed Rust contract.
/// This deliberately formats display-only values, never creating scalar editors.
pub(crate) fn display_value(
    data: &ConnectionPreview,
    column: &BoardColumn,
    format: UserDateFormat,
) -> String {
    let cell = data
        .columns
        .cells
        .iter()
        .find(|cell| cell.item_id == data.item_id && cell.column_id == column.id);
    if column.kind == ColumnKind::Status {
        return status(data, column).map_or_else(String::new, |choice| choice.label.clone());
    }
    let Some(cell) = cell else {
        return String::new();
    };
    display_cell(&cell.value, column, format, |id| {
        data.people
            .iter()
            .find(|person| person.id.to_string() == id)
            .map_or_else(|| id.to_owned(), |person| person.username.clone())
    })
}

pub(crate) fn display_cell(
    value: &CellValue,
    column: &BoardColumn,
    format: UserDateFormat,
    person_name: impl Fn(&str) -> String,
) -> String {
    match value {
        CellValue::Files(0) => String::new(),
        CellValue::Files(1) => "1 file".into(),
        CellValue::Files(count) => format!("{count} files"),
        CellValue::Text(value)
        | CellValue::LongText(value)
        | CellValue::Status(value)
        | CellValue::Number(value)
        | CellValue::Rating(value)
        | CellValue::Hour(value)
        | CellValue::Week(value)
        | CellValue::WorldClock(value) => value.clone().unwrap_or_default(),
        CellValue::Checkbox(value) => match value {
            Some(true) => "✓".into(),
            Some(false) => "—".into(),
            None => String::new(),
        },
        CellValue::Date(value) => value.as_ref().map_or_else(String::new, |value| {
            crate::groups::date_caption(&value.date, true, format)
        }),
        CellValue::Timeline(value) => value.as_ref().map_or_else(String::new, |value| {
            [value.start(), value.end()]
                .into_iter()
                .filter(|date| !date.is_empty())
                .map(|date| crate::groups::date_caption(date, true, format))
                .collect::<Vec<_>>()
                .join(" – ")
        }),
        // previewValue deliberately does not fall back to specialised scalar fields.
        CellValue::Link(_) | CellValue::ColorPicker(_) => String::new(),
        CellValue::Email(value) => value.as_ref().map_or("", |value| value.address()).into(),
        CellValue::Phone(value) => value.as_ref().map_or("", |value| value.number()).into(),
        CellValue::Country(_) | CellValue::Location(_) => String::new(),
        CellValue::Doc(value) => value.as_ref().map_or("", |value| value.title()).into(),
        CellValue::Vote(value) => value
            .as_ref()
            .map_or_else(String::new, |value| value.voters().len().to_string()),
        CellValue::ItemId(value)
        | CellValue::CreationLog(value)
        | CellValue::LastUpdated(value)
        | CellValue::AutoNumber(value)
        | CellValue::Button(value) => value.clone(),
        CellValue::People(value) => value.as_ref().map_or_else(String::new, |value| {
            value
                .people()
                .iter()
                .map(|id| person_name(id))
                .collect::<Vec<_>>()
                .join(", ")
        }),
        CellValue::Dropdown(value) => value.as_ref().map_or_else(String::new, |value| {
            value
                .label_ids()
                .iter()
                .map(|id| {
                    column
                        .labels
                        .iter()
                        .find(|label| label.id == *id)
                        .map_or_else(|| id.clone(), |label| label.name.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        }),
        CellValue::Tags(value) => value.as_ref().map_or_else(String::new, |value| {
            value
                .tags()
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" ")
        }),
        CellValue::ConnectBoards(value) => {
            if value.links.is_empty() {
                value.original_text.clone().unwrap_or_default()
            } else {
                value
                    .links
                    .iter()
                    .map(|link| link.item_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }
}
