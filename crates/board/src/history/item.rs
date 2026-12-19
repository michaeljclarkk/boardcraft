use crate::{
    BoardId, ItemId, columns,
    store::{self, SaveError, StoredItem},
};
use postgres::{GenericClient, Transaction};
use uuid::Uuid;

pub struct Entry {
    pub id: Uuid,
    pub item_id: Uuid,
    pub actor_id: Uuid,
    pub actor_name: String,
    pub occurred_at: String,
    pub field: String,
    pub before: String,
    pub after: String,
    pub revision: i64,
    pub column_id: Option<Uuid>,
}

/// Record actual group changes using the row revision accepted by the move.
pub fn record_group_moves(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor_id: Uuid,
    actor_name: &str,
    destination: &str,
    items: &[Uuid],
    previous_groups: &[String],
) -> Result<(), postgres::Error> {
    tx.execute(
        "INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,occurred_at,field,before_value,after_value)
         SELECT item.board_id,item.id,item.revision,$4,$5,statement_timestamp(),'GroupId',previous.group_id,$6
         FROM unnest($2::uuid[],$3::text[]) AS previous(item_id,group_id)
         JOIN board_items item ON item.board_id=$1 AND item.id=previous.item_id
         WHERE previous.group_id<>$6 AND item.group_id=$6",
        &[&board.as_uuid(), &items, &previous_groups, &actor_id, &actor_name, &destination],
    )?;
    Ok(())
}

/// Save the scalar value and its human-readable activity in the caller's transaction.
/// Label names are captured now so later label renames cannot rewrite history.
#[allow(clippy::too_many_arguments)]
pub fn set_status(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    revision: i64,
    value: Option<String>,
    actor: Uuid,
    actor_name: &str,
) -> Result<(columns::Cell, Option<String>), columns::Error> {
    // Match the schema writer's board-before-column lock order, including first edits.
    tx.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR SHARE",
        &[&board.as_uuid()],
    )?
    .ok_or(columns::Error::Missing)?;
    let (saved, previous) =
        columns::set_status_with_previous(tx, board, column, item, revision, value)?;
    record_status_change(
        tx,
        board,
        column,
        item,
        saved.revision,
        previous.as_deref(),
        saved.value.as_deref(),
        actor,
        actor_name,
    )?;
    Ok((saved, previous))
}

/// Record the original-to-final field change once, after automatic effects settle.
#[allow(clippy::too_many_arguments)]
pub fn record_status_change(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    revision: i64,
    previous: Option<&str>,
    value: Option<&str>,
    actor: Uuid,
    actor_name: &str,
) -> Result<(), columns::Error> {
    if previous != value {
        let field: String = tx
            .query_opt(
                "SELECT title FROM board_columns WHERE board_id=$1 AND id=$2 FOR SHARE",
                &[&board.as_uuid(), &column],
            )?
            .ok_or(columns::Error::Missing)?
            .get(0);
        let before = status_label(tx, column, previous)?;
        let after = status_label(tx, column, value)?;
        tx.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,column_id)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
            &[&board.as_uuid(),&item.as_uuid(),&revision,&actor,&actor_name,&field,&before,&after,&column])?;
    }
    Ok(())
}

/// Capture a typed cell's original-to-final values after the accepted automatic effects.
#[allow(clippy::too_many_arguments)]
pub fn record_cell_change(
    tx: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    revision: i64,
    created: bool,
    before: &store::CellValue,
    after: &store::CellValue,
    actor: Uuid,
    actor_name: &str,
) -> Result<(), store::ColumnError> {
    if before.kind() != after.kind() {
        return Err(store::ColumnError::Invalid);
    }
    if before == after && !created {
        return Ok(());
    }
    if let (store::CellValue::Status(before), store::CellValue::Status(after)) = (before, after) {
        return record_status_change(
            tx,
            board,
            column,
            item,
            revision,
            before.as_deref(),
            after.as_deref(),
            actor,
            actor_name,
        )
        .map_err(|error| match error {
            columns::Error::Missing => store::ColumnError::Missing,
            columns::Error::Invalid => store::ColumnError::Invalid,
            columns::Error::Conflict => store::ColumnError::Conflict,
            columns::Error::Store(error) => store::ColumnError::Database(error),
        });
    }
    let field: String = tx.query_opt("SELECT title FROM board_columns WHERE board_id=$1 AND id=$2 AND kind IN ('text','long_text','extract_info','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','people','dropdown','tags','number','rating','checkbox','date') AND state=0 FOR SHARE",
        &[&board.as_uuid(),&column])?.ok_or(store::ColumnError::Missing)?.get(0);
    let vote_before = match before {
        store::CellValue::Vote(Some(value)) => value.voters().join(","),
        _ => String::new(),
    };
    let vote_after = match after {
        store::CellValue::Vote(Some(value)) => value.voters().join(","),
        _ => String::new(),
    };
    let people_before = match before {
        store::CellValue::People(Some(value)) => value.people().join(","),
        _ => String::new(),
    };
    let people_after = match after {
        store::CellValue::People(Some(value)) => value.people().join(","),
        _ => String::new(),
    };
    let dropdown_before = match before {
        store::CellValue::Dropdown(Some(value)) => value.label_ids().join(","),
        _ => String::new(),
    };
    let dropdown_after = match after {
        store::CellValue::Dropdown(Some(value)) => value.label_ids().join(","),
        _ => String::new(),
    };
    let tags_before = match before {
        store::CellValue::Tags(value) => Some(tags_activity_value(
            value.as_ref().map_or(&[], store::TagsValue::tags),
        )),
        _ => None,
    };
    let tags_after = match after {
        store::CellValue::Tags(value) => Some(tags_activity_value(
            value.as_ref().map_or(&[], store::TagsValue::tags),
        )),
        _ => None,
    };
    let changes = if let (store::CellValue::Date(before), store::CellValue::Date(after)) =
        (before, after)
    {
        vec![
            (
                Some(before.as_ref().map_or("", |v| v.date.as_str())),
                Some(after.as_ref().map_or("", |v| v.date.as_str())),
            ),
            (
                Some(
                    before
                        .as_ref()
                        .and_then(|v| v.time.as_deref())
                        .unwrap_or(""),
                ),
                Some(after.as_ref().and_then(|v| v.time.as_deref()).unwrap_or("")),
            ),
        ]
    } else if let (store::CellValue::Link(before), store::CellValue::Link(after)) = (before, after)
    {
        // Capture nullable properties before projecting them to visible text.
        // A real URL change can also capture null -> empty label as Empty -> Empty.
        vec![
            (
                before.as_ref().map(store::LinkValue::url),
                after.as_ref().map(store::LinkValue::url),
            ),
            (
                before.as_ref().and_then(store::LinkValue::label),
                after.as_ref().and_then(store::LinkValue::label),
            ),
        ]
    } else if let (store::CellValue::Email(before), store::CellValue::Email(after)) =
        (before, after)
    {
        vec![
            (
                before.as_ref().map(store::EmailValue::address),
                after.as_ref().map(store::EmailValue::address),
            ),
            (
                before.as_ref().and_then(store::EmailValue::label),
                after.as_ref().and_then(store::EmailValue::label),
            ),
        ]
    } else if let (store::CellValue::Phone(before), store::CellValue::Phone(after)) =
        (before, after)
    {
        vec![
            (
                before.as_ref().map(store::PhoneValue::number),
                after.as_ref().map(store::PhoneValue::number),
            ),
            (
                before.as_ref().and_then(store::PhoneValue::country),
                after.as_ref().and_then(store::PhoneValue::country),
            ),
        ]
    } else if let (store::CellValue::Country(before), store::CellValue::Country(after)) =
        (before, after)
    {
        vec![
            (
                before.as_ref().map(store::CountryValue::code),
                after.as_ref().map(store::CountryValue::code),
            ),
            (
                before.as_ref().map(store::CountryValue::name),
                after.as_ref().map(store::CountryValue::name),
            ),
        ]
    } else if let (store::CellValue::Location(before), store::CellValue::Location(after)) =
        (before, after)
    {
        vec![
            (
                before.as_ref().map(store::LocationValue::address),
                after.as_ref().map(store::LocationValue::address),
            ),
            (
                before.as_ref().map(store::LocationValue::latitude),
                after.as_ref().map(store::LocationValue::latitude),
            ),
            (
                before.as_ref().map(store::LocationValue::longitude),
                after.as_ref().map(store::LocationValue::longitude),
            ),
        ]
    } else if let (store::CellValue::Timeline(before), store::CellValue::Timeline(after)) =
        (before, after)
    {
        vec![
            (
                before.as_ref().map(store::TimelineValue::start),
                after.as_ref().map(store::TimelineValue::start),
            ),
            (
                before.as_ref().map(store::TimelineValue::end),
                after.as_ref().map(store::TimelineValue::end),
            ),
        ]
    } else if let (store::CellValue::Doc(before), store::CellValue::Doc(after)) = (before, after) {
        vec![
            (
                before.as_ref().map(store::DocValue::title),
                after.as_ref().map(store::DocValue::title),
            ),
            (
                before.as_ref().map(store::DocValue::html),
                after.as_ref().map(store::DocValue::html),
            ),
        ]
    } else if matches!(
        (before, after),
        (store::CellValue::Vote(_), store::CellValue::Vote(_))
    ) {
        vec![(Some(vote_before.as_str()), Some(vote_after.as_str()))]
    } else if matches!(
        (before, after),
        (store::CellValue::People(_), store::CellValue::People(_))
    ) {
        vec![(Some(people_before.as_str()), Some(people_after.as_str()))]
    } else if matches!(
        (before, after),
        (store::CellValue::Dropdown(_), store::CellValue::Dropdown(_))
    ) {
        vec![(
            Some(dropdown_before.as_str()),
            Some(dropdown_after.as_str()),
        )]
    } else if matches!(
        (before, after),
        (store::CellValue::Tags(_), store::CellValue::Tags(_))
    ) {
        // LabelIds is one exact JSON array property. Joining loses membership
        // boundaries (e.g. ["a,b"] versus ["a","b"]) and must not decide no-ops.
        vec![(
            if created {
                None
            } else {
                tags_before.as_deref()
            },
            tags_after.as_deref(),
        )]
    } else {
        vec![(Some(cell_caption(before)), Some(cell_caption(after)))]
    };
    let created_empty_text =
        created && matches!(after, store::CellValue::LongText(Some(value)) if value.is_empty());
    for (before, after) in changes
        .into_iter()
        .filter(|(before, after)| before != after || created_empty_text)
    {
        // Compare full values before clipping: a changed tail still creates
        // activity even when the two captured prefixes are identical.
        let before = activity_value(before.unwrap_or(""))?;
        let after = activity_value(after.unwrap_or(""))?;
        tx.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,column_id)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
            &[&board.as_uuid(),&item.as_uuid(),&revision,&actor,&actor_name,&field,&before,&after,&column])?;
    }
    if created {
        // Added source cells also capture their two default empty collections.
        // Each is its own activity entry, even when the scalar itself is null.
        // Tags already captured LabelIds above; only its default People array remains.
        let empty_collections: i32 = if matches!(after, store::CellValue::Tags(_)) {
            1
        } else {
            2
        };
        tx.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value,column_id)
            SELECT $1,$2,$3,$4,$5,$6,'','[]',$7 FROM generate_series(1,$8)",
            &[&board.as_uuid(),&item.as_uuid(),&revision,&actor,&actor_name,&field,&column,&empty_collections])?;
    }
    Ok(())
}

// Match System.Text.Json's default array spelling, including its Basic Latin
// encoder. Captures are compared in full before the existing 1,000-unit clip.
fn tags_activity_value(tags: &[String]) -> String {
    use std::fmt::Write;
    let mut json = String::from("[");
    for (index, tag) in tags.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        json.push('"');
        for ch in tag.chars() {
            match ch {
                '\\' => json.push_str("\\\\"),
                '\u{08}' => json.push_str("\\b"),
                '\u{09}' => json.push_str("\\t"),
                '\u{0a}' => json.push_str("\\n"),
                '\u{0c}' => json.push_str("\\f"),
                '\u{0d}' => json.push_str("\\r"),
                ' '..='~' if !matches!(ch, '"' | '\'' | '&' | '+' | '<' | '>' | '`') => {
                    json.push(ch)
                }
                _ => {
                    let mut units = [0u16; 2];
                    for unit in ch.encode_utf16(&mut units) {
                        let _ = write!(json, "\\u{unit:04X}");
                    }
                }
            }
        }
        json.push('"');
    }
    json.push(']');
    json
}

fn activity_value(value: &str) -> Result<&str, store::ColumnError> {
    let mut units = 0;
    for (offset, ch) in value.char_indices() {
        let next = units + ch.len_utf16();
        if next > 1_000 {
            // The application clips UTF-16 and its database encoder rejects a
            // split surrogate. Reject the whole transaction, without replacing
            // that character or silently capturing a different prefix.
            return if units == 1_000 {
                Ok(&value[..offset])
            } else {
                Err(store::ColumnError::HistoryEncoding)
            };
        }
        units = next;
    }
    Ok(value)
}

fn cell_caption(value: &store::CellValue) -> &str {
    match value {
        store::CellValue::Checkbox(Some(true)) => "True",
        store::CellValue::Checkbox(Some(false)) => "False",
        store::CellValue::Checkbox(None) => "",
        _ => value.content().unwrap_or(""),
    }
}

fn status_label(
    tx: &mut impl GenericClient,
    column: Uuid,
    value: Option<&str>,
) -> Result<String, postgres::Error> {
    match value {
        Some(key) => Ok(tx
            .query_one(
                "SELECT label FROM status_labels WHERE column_id=$1 AND key=$2",
                &[&column, &key],
            )?
            .get(0)),
        None => Ok(String::new()),
    }
}

/// `before` is the title under the rename's row lock, not a preliminary read.
pub fn rename_item(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    revision: i64,
    draft: &str,
    actor: Uuid,
    actor_name: &str,
) -> Result<(StoredItem, bool, String), SaveError> {
    let (before, saved) = store::rename_with_previous(tx, board, item, revision, draft)?;
    let changed = before != saved.title;
    if changed {
        tx.execute("INSERT INTO item_activity(board_id,item_id,revision,actor_id,actor_name,field,before_value,after_value)
            VALUES ($1,$2,$3,$4,$5,'name',$6,$7)", &[&board.as_uuid(),&item.as_uuid(),&saved.revision,&actor,&actor_name,&before,&saved.title]).map_err(SaveError::Database)?;
    }
    Ok((saved, changed, before))
}

pub fn entries(
    tx: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
) -> Result<Vec<Entry>, postgres::Error> {
    tx.query("SELECT actor_id,actor_name,to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),field,before_value,after_value,revision,id,column_id,item_id
        FROM item_activity WHERE board_id=$1 AND item_id=$2 ORDER BY revision DESC,occurred_at DESC,id", &[&board.as_uuid(),&item.as_uuid()])?.into_iter().map(|r| Ok(Entry{id:r.try_get(7)?,item_id:r.try_get(9)?,actor_id:r.try_get(0)?,actor_name:r.try_get(1)?,occurred_at:r.try_get(2)?,field:r.try_get(3)?,before:r.try_get(4)?,after:r.try_get(5)?,revision:r.try_get(6)?,column_id:r.try_get(8)?})).collect()
}

/// Newest-first board activity, bounded by the caller's offset and limit.
pub fn board_entries(
    tx: &mut Transaction<'_>,
    board: BoardId,
    offset: i64,
    limit: i64,
) -> Result<Vec<Entry>, postgres::Error> {
    tx.query("SELECT actor_id,actor_name,to_char(occurred_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),field,before_value,after_value,revision,id,column_id,item_id
        FROM item_activity WHERE board_id=$1 ORDER BY occurred_at DESC,id DESC OFFSET $2 LIMIT $3", &[&board.as_uuid(),&offset,&limit])?.into_iter().map(|r| Ok(Entry{id:r.try_get(7)?,item_id:r.try_get(9)?,actor_id:r.try_get(0)?,actor_name:r.try_get(1)?,occurred_at:r.try_get(2)?,field:r.try_get(3)?,before:r.try_get(4)?,after:r.try_get(5)?,revision:r.try_get(6)?,column_id:r.try_get(8)?})).collect()
}
