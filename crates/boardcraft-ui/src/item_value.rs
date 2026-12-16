//! One field-display rule for linked items, the item screen and search results.
use boardcraft_mobile_edit_client::{
    BoardColumn, CellValue, ColumnKind, ConnectionPreview, ItemAuditStamp, StatusChoice,
    UserDateFormat, UserPresentation, UserTimeFormat,
};
use gpui_kit::component::calendar::Date;

pub(crate) fn progress_decimal(points: u32) -> String {
    match points % 100 {
        0 => (points / 100).to_string(),
        part if part % 10 == 0 => format!("{}.{}", points / 100, part / 10),
        part => format!("{}.{part:02}", points / 100),
    }
}

pub(crate) fn audit_caption(
    stamp: &ItemAuditStamp,
    personal: &UserPresentation,
    with_actor: bool,
) -> String {
    if stamp.at.is_empty() {
        // Older servers sent a complete caption in the text payload.
        return if with_actor
            || (stamp.actor_id.is_none() && stamp.actor_name != "Unknown source person")
        {
            stamp.actor_name.clone()
        } else {
            String::new()
        };
    }
    let timestamp =
        local_timestamp_caption(&stamp.local_date, &stamp.local_time, personal, !with_actor)
            .unwrap_or_else(|| stamp.at.clone());
    if with_actor && !stamp.actor_name.is_empty() {
        format!("{} · {timestamp}", stamp.actor_name)
    } else {
        timestamp
    }
}

pub(crate) fn local_timestamp_caption(
    date: &str,
    time: &str,
    personal: &UserPresentation,
    unpadded_hour: bool,
) -> Option<String> {
    let Date::Single(Some(date)) = Date::Single(date.parse().ok()) else {
        return None;
    };
    let month = date.strftime("%B");
    let day = date.day();
    let year = date.year();
    let clock = crate::groups::hour_caption(time, personal);
    let clock = if unpadded_hour && personal.time_format == UserTimeFormat::TwelveHour {
        clock.strip_prefix('0').unwrap_or(&clock)
    } else {
        &clock
    };
    Some(match personal.date_format {
        UserDateFormat::DayFirst => format!("{day} {month}, {year} at {clock}"),
        UserDateFormat::MonthFirst => format!("{month} {day}, {year} at {clock}"),
    })
}

pub(crate) fn tracked_duration(
    value: &boardcraft_mobile_edit_client::TimeTrackingValue,
    now: i64,
) -> String {
    let running = value
        .running_since
        .as_deref()
        .and_then(crate::inbox::instant_millis)
        .map_or(0, |start| now.saturating_sub(start).max(0) / 1_000);
    let seconds = value.completed_seconds.saturating_add(running).max(0);
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub(crate) fn audit_age(at: &str, now_millis: i64) -> Option<String> {
    let minutes = now_millis.saturating_sub(crate::inbox::instant_millis(at)?) / 60_000;
    if minutes < 1 {
        return Some("Just now".into());
    }
    let (count, unit) = if minutes < 60 {
        (minutes, "minute")
    } else if minutes < 1_440 {
        (minutes / 60, "hour")
    } else {
        (minutes / 1_440, "day")
    };
    Some(format!(
        "{count} {unit}{} ago",
        if count == 1 { "" } else { "s" }
    ))
}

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
    personal: &UserPresentation,
    compact_preview: bool,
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
    display_cell(&cell.value, column, personal, compact_preview, |id| {
        if let Some(team_id) = id.strip_prefix("team:") {
            return data
                .team_names
                .iter()
                .find(|team| team.id.to_string() == team_id)
                .map_or_else(|| "Unavailable team".to_owned(), |team| team.name.clone());
        }
        data.people
            .iter()
            .find(|person| person.id.to_string() == id)
            .map_or_else(|| id.to_owned(), |person| person.username.clone())
    })
}

pub(crate) fn display_cell(
    value: &CellValue,
    column: &BoardColumn,
    personal: &UserPresentation,
    compact_preview: bool,
    person_name: impl Fn(&str) -> String,
) -> String {
    let format = personal.date_format;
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
        CellValue::Country(_) => String::new(),
        CellValue::Location(value) => value.as_ref().map_or_else(String::new, |value| {
            if compact_preview {
                value.address().into()
            } else {
                format!(
                    "{} ({}, {})",
                    value.address(),
                    value.latitude(),
                    value.longitude()
                )
            }
        }),
        CellValue::Doc(value) => value.as_ref().map_or("", |value| value.title()).into(),
        CellValue::Vote(value) => value
            .as_ref()
            .map_or_else(String::new, |value| value.voters().len().to_string()),
        CellValue::CreationLog(stamp) | CellValue::LastUpdated(stamp) => {
            audit_caption(stamp, personal, compact_preview)
        }
        CellValue::ProgressTracking(points) => format!("{}%", progress_decimal(u32::from(*points))),
        CellValue::Formula(value) if compact_preview => value
            .error
            .as_ref()
            .or(value.number_text.as_ref())
            .cloned()
            .unwrap_or_default(),
        CellValue::Formula(value) if !value.applicable => "Not applicable".into(),
        CellValue::Formula(value) => value.error.as_ref().map_or_else(
            || value.number_text.clone().unwrap_or_default(),
            |error| format!("Error: {error}"),
        ),
        CellValue::Mirror(value) => value
            .issue
            .as_ref()
            .or(value.number_result.as_ref())
            .cloned()
            .unwrap_or_else(|| {
                value
                    .values
                    .iter()
                    .filter_map(|entry| entry.text.as_deref())
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
        CellValue::TimeTracking(value) => {
            let mut duration = tracked_duration(value, crate::inbox::now_millis());
            if value.running_since.is_some() && !compact_preview {
                duration.push_str(" (running)");
            }
            duration
        }
        CellValue::ItemId(value) | CellValue::AutoNumber(value) | CellValue::Button(value) => {
            value.clone()
        }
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
        CellValue::ExtractInfo(value) => value.clone().unwrap_or_default(),
        CellValue::ConnectBoards(value) | CellValue::Dependency(value) => {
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

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn location_fields_show_the_address_and_preserve_mobile_coordinate_text() {
        let column: BoardColumn = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::from_u128(501),
            "title": "Location",
            "kind": "location",
            "position": 1,
            "width": 160,
            "revision": 1,
        }))
        .unwrap();
        let personal = UserPresentation::default();
        let value = CellValue::Location(Some(boardcraft_mobile_edit_client::LocationValue::new(
            "Brisbane North · HQ".into(),
            "-27.45000".into(),
            "+153.024000".into(),
        )));
        assert_eq!(
            display_cell(&value, &column, &personal, true, str::to_owned),
            "Brisbane North · HQ"
        );
        assert_eq!(
            display_cell(&value, &column, &personal, false, str::to_owned),
            "Brisbane North · HQ (-27.45000, +153.024000)"
        );
        for compact in [true, false] {
            assert_eq!(
                display_cell(
                    &CellValue::Location(None),
                    &column,
                    &personal,
                    compact,
                    str::to_owned
                ),
                ""
            );
        }
    }

    #[test]
    fn audit_age_keeps_day_units_and_accepts_fractional_timestamps() {
        let at = "2026-12-03T12:00:00.123456Z";
        let now = crate::inbox::instant_millis(at).unwrap();
        for (elapsed, expected) in [
            (-60_000, "Just now"),
            (59_999, "Just now"),
            (60_000, "1 minute ago"),
            (120_000, "2 minutes ago"),
            (3_600_000, "1 hour ago"),
            (86_400_000, "1 day ago"),
            (86_400_000 * 31, "31 days ago"),
        ] {
            assert_eq!(audit_age(at, now + elapsed).as_deref(), Some(expected));
        }
        assert_eq!(audit_age("2026-12-03 12:00", now), None);
    }
}
