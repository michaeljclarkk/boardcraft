use super::{
    ItemImportColumn, ItemImportConfig, ItemImportDuplicates, ItemImportError, ItemImportIssue,
    ItemImportReceipt, STALE_BOARD, csv::Table, rejected,
};
use crate::{
    BoardId, ItemId, automation, columns as status, history, interactive_title,
    store::{
        CellValue, ColumnError, ColumnKind, CreateColumn, CreateError, DateValue, PeopleValue,
        ReorderError, SaveError,
        columns::{exact_number, number_can_round, valid_date},
        create_column, create_group_item, current_cell, current_item,
        group_lifecycle::check_active_group_limit,
        save_cell,
    },
};
use postgres::Transaction;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

struct Column {
    id: Uuid,
    title: String,
    kind: ColumnKind,
    create: bool,
}

struct NewLabel {
    column: Uuid,
    key: String,
    name: String,
}

struct PreparedRow {
    number: u32,
    name: String,
    values: Vec<(Uuid, CellValue)>,
}

pub(super) struct Prepared {
    columns: Vec<Column>,
    labels: Vec<NewLabel>,
    rows: Vec<PreparedRow>,
    match_column: Option<Uuid>,
    pub issue_count: u32,
    pub issues: Vec<ItemImportIssue>,
}

impl Prepared {
    fn issue(&mut self, row: u32, column: &str, value: &str, message: &str) {
        self.issue_count += 1;
        if self.issues.len() < 50 {
            self.issues.push(ItemImportIssue {
                row,
                column: column.chars().take(160).collect(),
                value: value.chars().take(512).collect(),
                message: message.into(),
            });
        }
    }
}

fn scoped_board_revision(
    tx: &mut Transaction<'_>,
    board: BoardId,
    apply: bool,
) -> Result<i64, ItemImportError> {
    let query = if apply {
        "SELECT revision FROM boards WHERE id=$1 FOR NO KEY UPDATE"
    } else {
        "SELECT revision FROM boards WHERE id=$1 FOR SHARE"
    };
    Ok(tx
        .query_opt(query, &[&board.as_uuid()])?
        .ok_or(ItemImportError::Missing)?
        .get(0))
}

fn stable_id(tx: &mut Transaction<'_>, import: Uuid, key: &str) -> Result<Uuid, ItemImportError> {
    Ok(tx
        .query_one(
            "SELECT md5($1::uuid::text || ':item-import:' || $2::text)::uuid",
            &[&import, &key],
        )?
        .get(0))
}

fn spreadsheet_kind(kind: ColumnKind) -> bool {
    matches!(
        kind,
        ColumnKind::Text
            | ColumnKind::ExtractInfo
            | ColumnKind::Status
            | ColumnKind::People
            | ColumnKind::Date
            | ColumnKind::Checkbox
            | ColumnKind::Number
    )
}

pub(super) fn prepare(
    tx: &mut Transaction<'_>,
    board: BoardId,
    import: Uuid,
    table: &Table,
    config: &ItemImportConfig,
    apply: bool,
) -> Result<Prepared, ItemImportError> {
    if scoped_board_revision(tx, board, apply)? != config.board_revision {
        return Err(ItemImportError::Conflict(STALE_BOARD.into()));
    }
    if let Some(group) = &config.group_id
        && tx
            .query_opt(
                "SELECT 1 FROM board_groups WHERE board_id=$1 AND id=$2 AND active AND NOT deleted",
                &[&board.as_uuid(), &group],
            )?
            .is_none()
    {
        return Err(rejected(
            "Choose an active group on this board or New group.",
        ));
    }
    let name_index = config.item_name_index as usize;
    if name_index >= table.headers.len() {
        return Err(rejected("Choose the Item column."));
    }
    let active_columns = tx.query(
        "SELECT id,title,kind FROM board_columns WHERE board_id=$1 AND state=0",
        &[&board.as_uuid()],
    )?;
    let active: HashMap<Uuid, (String, String)> = active_columns
        .iter()
        .map(|row| (row.get(0), (row.get(1), row.get(2))))
        .collect();
    let mut seen_sources = HashSet::new();
    let mut seen_targets = HashSet::new();
    let mut mappings = Vec::new();
    for mapping in &config.columns {
        let index = mapping.source_index as usize;
        let header = table
            .headers
            .get(index)
            .ok_or_else(|| rejected("Choose a source column from this file."))?;
        if !seen_sources.insert(index) {
            return Err(rejected("Map each source column only once."));
        }
        if !mapping.create_column && mapping.column_id.is_none() {
            continue;
        }
        if index == name_index {
            return Err(rejected(
                "The item-name source column cannot also map to a data column.",
            ));
        }
        let column = if mapping.create_column {
            if mapping.column_id.is_some() || header.encode_utf16().count() > 160 {
                return Err(rejected(
                    "Choose a valid new column name from the spreadsheet header.",
                ));
            }
            Column {
                id: stable_id(tx, import, &format!("column:{index}"))?,
                title: header.clone(),
                kind: ColumnKind::Text,
                create: true,
            }
        } else {
            let id = mapping
                .column_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or_else(|| {
                    rejected("Choose an available spreadsheet-compatible column on this board.")
                })?;
            let (title, kind) = active.get(&id).ok_or_else(|| {
                rejected("Choose an available spreadsheet-compatible column on this board.")
            })?;
            let kind = ColumnKind::read(kind).map_err(column_error)?;
            if !spreadsheet_kind(kind) {
                return Err(rejected(
                    "Choose an available spreadsheet-compatible column on this board, or Don't import column.",
                ));
            }
            Column {
                id,
                title: title.clone(),
                kind,
                create: false,
            }
        };
        if !seen_targets.insert(column.id) {
            return Err(rejected("Map each board column only once."));
        }
        mappings.push((mapping, column));
    }
    if active.len() + mappings.iter().filter(|(_, column)| column.create).count() > 200 {
        return Err(rejected(
            "The board would exceed 200 columns. Map to existing columns or choose Don't import.",
        ));
    }
    let match_column = if config.duplicates == ItemImportDuplicates::Add
        || config.match_column_id == "$name"
    {
        None
    } else {
        let selected = Uuid::parse_str(&config.match_column_id)
            .ok()
            .filter(|selected| {
                mappings
                    .iter()
                    .any(|(_, column)| !column.create && column.id == *selected)
            })
            .ok_or_else(|| rejected("Match duplicates by Item or an existing mapped column."))?;
        Some(selected)
    };
    let mut prepared = Prepared {
        rows: Vec::with_capacity(table.rows.len()),
        labels: Vec::new(),
        columns: Vec::new(),
        match_column,
        issue_count: 0,
        issues: Vec::new(),
    };
    let mut labels = HashMap::new();
    for (_, column) in &mappings {
        if column.kind == ColumnKind::Status {
            let choices = status::read_status_labels(tx, board, column.id).map_err(status_error)?;
            let mut names: HashMap<String, Vec<String>> = HashMap::new();
            for choice in choices {
                names.entry(choice.label).or_default().push(choice.key);
            }
            labels.insert(column.id, names);
        }
    }
    let assignable: HashSet<Uuid> = {
        let ids: Vec<Uuid> = mappings
            .iter()
            .filter(|(_, column)| column.kind == ColumnKind::People)
            .flat_map(|(mapping, _)| &mapping.people)
            .flat_map(|person| &person.person_ids)
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if ids.is_empty() {
            HashSet::new()
        } else {
            tx.query(
                "SELECT id FROM accounts WHERE active AND role IN ('owner','member') AND id=ANY($1)",
                &[&ids],
            )?
            .into_iter()
            .map(|row| row.get(0))
            .collect()
        }
    };
    for row in &table.rows {
        let raw_name = &row.values[name_index];
        let name = match interactive_title(raw_name) {
            Ok(name) if raw_name.encode_utf16().count() <= 255 => name,
            _ => {
                prepared.issue(
                    row.number,
                    &table.headers[name_index],
                    raw_name,
                    "Item names must contain 1–255 characters. Choose a different item-name column or correct the source.",
                );
                continue;
            }
        };
        let mut values = Vec::new();
        for (mapping, column) in &mappings {
            let raw = &row.values[mapping.source_index as usize];
            if raw.is_empty() {
                continue;
            }
            let value = if column.kind == ColumnKind::Status {
                let choices = labels.get_mut(&column.id).expect("mapped status labels");
                match choices.get(raw).map(Vec::as_slice) {
                    Some([key]) => Ok(CellValue::Status(Some(key.clone()))),
                    Some(_) => Err(
                        "This value matches more than one status label. Resolve its labels before importing.",
                    ),
                    None if choices.values().map(Vec::len).sum::<usize>() >= 250
                        || raw.encode_utf16().count() > 160 =>
                    {
                        Err(
                            "Choose a status label up to 160 characters within the column's label limit.",
                        )
                    }
                    None => {
                        let key = format!(
                            "l-{}",
                            stable_id(tx, import, &format!("label:{}:{raw}", column.id))?
                        );
                        choices.insert(raw.clone(), vec![key.clone()]);
                        prepared.labels.push(NewLabel {
                            column: column.id,
                            key: key.clone(),
                            name: raw.clone(),
                        });
                        Ok(CellValue::Status(Some(key)))
                    }
                }
            } else {
                convert(column.kind, raw, mapping, &assignable)
            };
            match value {
                Ok(value) => values.push((column.id, value)),
                Err(message) => prepared.issue(row.number, &column.title, raw, message),
            }
        }
        prepared.rows.push(PreparedRow {
            number: row.number,
            name: name.to_owned(),
            values,
        });
    }
    prepared.columns = mappings
        .into_iter()
        .map(|(_, column)| column)
        .filter(|column| column.create)
        .collect();
    Ok(prepared)
}

fn convert(
    kind: ColumnKind,
    raw: &str,
    mapping: &ItemImportColumn,
    assignable: &HashSet<Uuid>,
) -> Result<CellValue, &'static str> {
    match kind {
        ColumnKind::Text => Ok(CellValue::Text(Some(raw.to_owned()))),
        ColumnKind::ExtractInfo => Ok(CellValue::ExtractInfo(Some(raw.to_owned()))),
        ColumnKind::Checkbox => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" | "v" | "x" | "checked" => Ok(CellValue::Checkbox(Some(true))),
            "false" | "no" | "0" | "unchecked" => Ok(CellValue::Checkbox(Some(false))),
            _ => Err("Use true/false, yes/no, 1/0, v/x or checked/unchecked, or preserve it as Text."),
        },
        ColumnKind::Date => parse_date(raw, &mapping.date_format).map(|date| CellValue::Date(Some(DateValue::new(date, None))))
            .ok_or("Choose the matching date format (ISO, day/month/year or month/day/year), correct the value, or preserve it as Text."),
        ColumnKind::Number => parse_number(raw, &mapping.number_format).map(|number| CellValue::Number(Some(number))),
        ColumnKind::People => {
            let identities = mapping.people.iter().filter(|person| person.source == raw)
                .flat_map(|person| &person.person_ids);
            let mut seen = HashSet::new();
            let mut ids = Vec::new();
            for id in identities {
                let identity = Uuid::parse_str(id).ok().filter(|id| assignable.contains(id))
                    .ok_or("Map this exact source value to local people, or change the column to Text to preserve it.")?;
                if seen.insert(identity) {
                    ids.push(identity.to_string());
                }
            }
            if ids.is_empty() || ids.len() > 100 {
                return Err("Map this exact source value to local people, or change the column to Text to preserve it.");
            }
            Ok(CellValue::People(Some(PeopleValue::new(ids))))
        }
        _ => Err("Choose a spreadsheet-compatible column."),
    }
}

fn parse_date(value: &str, format: &str) -> Option<String> {
    if valid_date(value) {
        return Some(value.to_owned());
    }
    let separator = if value.contains('/') {
        '/'
    } else if value.contains('-') {
        '-'
    } else if format == "dmy" && value.contains('.') {
        '.'
    } else {
        return None;
    };
    let mut parts = value.split(separator);
    let first = parts.next()?;
    let second = parts.next()?;
    let year = parts.next()?;
    if parts.next().is_some()
        || year.len() != 4
        || !(1..=2).contains(&first.len())
        || !(1..=2).contains(&second.len())
        || !first
            .bytes()
            .chain(second.bytes())
            .chain(year.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (day, month) = match format {
        "dmy" => (first, second),
        "mdy" => (second, first),
        _ => return None,
    };
    let result = format!("{year}-{month:0>2}-{day:0>2}");
    valid_date(&result).then_some(result)
}

fn parse_number(value: &str, format: &str) -> Result<String, &'static str> {
    const INVALID_NUMBER: &str =
        "Choose the matching decimal separator, correct the numeric value, or preserve it as Text.";
    let (decimal, grouping) = if format == "comma" {
        (',', '.')
    } else {
        ('.', ',')
    };
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (whole, fraction) = unsigned.split_once(decimal).unwrap_or((unsigned, ""));
    if whole.contains(grouping) {
        let mut groups = whole.split(grouping);
        let first = groups.next().unwrap_or_default();
        if !(1..=3).contains(&first.len()) || !groups.all(|group| group.len() == 3) {
            return Err(INVALID_NUMBER);
        }
    }
    if !whole
        .bytes()
        .all(|b| b.is_ascii_digit() || b == grouping as u8)
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(INVALID_NUMBER);
    }
    let numeric = value.replace(grouping, "").replace(decimal, ".");
    exact_number(&numeric).ok_or_else(|| if number_can_round(&numeric) {
        "This number cannot be represented exactly without rounding. Preserve it as Text to keep every digit."
    } else { INVALID_NUMBER })
}

fn column_error(error: ColumnError) -> ItemImportError {
    match error {
        ColumnError::Database(error) => ItemImportError::Database(error),
        ColumnError::Missing | ColumnError::Conflict => {
            ItemImportError::Conflict(STALE_BOARD.into())
        }
        _ => rejected(
            "A mapped cell or column could not be saved. Review the mapping and try again.",
        ),
    }
}

fn status_error(error: status::Error) -> ItemImportError {
    match error {
        status::Error::Store(error) => ItemImportError::Database(error),
        status::Error::Missing | status::Error::Conflict => {
            ItemImportError::Conflict(STALE_BOARD.into())
        }
        status::Error::Invalid => rejected("A mapped status label could not be saved."),
    }
}

fn engine_error(error: automation::EngineError) -> ItemImportError {
    match error {
        automation::EngineError::Database(error) => ItemImportError::Database(error),
        automation::EngineError::Rejected(message) => rejected(message),
    }
}

fn item_error(error: SaveError) -> ItemImportError {
    match error {
        SaveError::Database(error) => ItemImportError::Database(error),
        _ => ItemImportError::Conflict(
            "A matching item is no longer available. Review the file again.".into(),
        ),
    }
}

fn rename_error(error: history::RenameError) -> ItemImportError {
    match error {
        history::RenameError::Database(error) => ItemImportError::Database(error),
        history::RenameError::AutomationRejected(message) => rejected(message),
        history::RenameError::Rejected(_) | history::RenameError::Conflict { .. } => {
            ItemImportError::Conflict(
                "A matching item is no longer available. Review the file again.".into(),
            )
        }
    }
}

fn created_item_error(error: CreateError) -> ItemImportError {
    match error {
        CreateError::Database(error) => ItemImportError::Database(error),
        CreateError::Collision => ItemImportError::Conflict(STALE_BOARD.into()),
        CreateError::InvalidGroup | CreateError::InvalidTitle => {
            rejected("An imported item could not be created in the selected group.")
        }
    }
}

fn event_values(value: &CellValue) -> Vec<String> {
    match value {
        CellValue::People(Some(value)) => value.people().to_vec(),
        CellValue::Date(Some(value)) => std::iter::once(value.date.clone())
            .chain(value.time.clone())
            .collect(),
        _ => value.content().into_iter().map(str::to_owned).collect(),
    }
}

fn match_values(value: &CellValue) -> Vec<String> {
    let mut values = match value {
        CellValue::Number(Some(value)) if value.contains('.') => {
            vec![value.trim_end_matches('0').trim_end_matches('.').to_owned()]
        }
        _ => event_values(value),
    };
    values.sort();
    values
}

fn row_key(row: &PreparedRow, column: Option<Uuid>) -> Vec<String> {
    match column {
        None => vec![row.name.clone()],
        Some(column) => row
            .values
            .iter()
            .find(|(id, _)| *id == column)
            .map_or_else(Vec::new, |(_, value)| match_values(value)),
    }
}

pub(super) fn apply(
    tx: &mut Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    actor_name: &str,
    import: Uuid,
    config: &ItemImportConfig,
    prepared: Prepared,
) -> Result<ItemImportReceipt, ItemImportError> {
    let mut candidate_rows: HashMap<Vec<String>, Vec<ItemId>> = HashMap::new();
    let mut receipt = ItemImportReceipt::default();
    let mut originals = HashSet::new();
    let mut chosen = Vec::new();
    let match_column = prepared.match_column;
    if config.duplicates != ItemImportDuplicates::Add {
        let wanted: HashSet<_> = prepared
            .rows
            .iter()
            .map(|row| row_key(row, match_column))
            .filter(|key| !key.is_empty())
            .collect();
        let existing = tx.query(
            "SELECT i.id,i.title FROM board_items i JOIN board_groups g
                ON (g.board_id,g.id)=(i.board_id,i.group_id)
             WHERE i.board_id=$1 AND i.state=0 AND i.parent_item_id IS NULL AND g.active AND NOT g.deleted",
            &[&board.as_uuid()],
        )?;
        for row in existing {
            let item = ItemId::new(row.get(0))
                .ok_or_else(|| rejected("A matching item has no identity."))?;
            let key = match match_column {
                None => vec![row.get(1)],
                Some(column) => match_values(
                    &current_cell(tx, board, column, item)
                        .map_err(column_error)?
                        .value,
                ),
            };
            if wanted.contains(&key) {
                candidate_rows.entry(key).or_default().push(item);
            }
        }
    }
    for row in prepared.rows {
        let key = row_key(&row, match_column);
        let existing = candidate_rows.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        match config.duplicates {
            ItemImportDuplicates::Add => chosen.push((row, None)),
            ItemImportDuplicates::Skip
                if !key.is_empty() && (!existing.is_empty() || !originals.insert(key.clone())) =>
            {
                receipt.skipped += 1;
            }
            ItemImportDuplicates::Skip => chosen.push((row, None)),
            ItemImportDuplicates::Update
                if !key.is_empty() && (existing.len() > 1 || !originals.insert(key)) =>
            {
                return Err(rejected(
                    "More than one row has the same matching value. Resolve duplicate matches or choose Add/Skip so no existing item is overwritten ambiguously.",
                ));
            }
            ItemImportDuplicates::Update => chosen.push((row, existing.first().copied())),
        }
    }
    let single_update = if let [(_, Some(item))] = chosen.as_slice()
        && prepared.columns.is_empty()
        && prepared.labels.is_empty()
    {
        let group: String = tx
            .query_one(
                "SELECT group_id FROM board_items WHERE board_id=$1 AND id=$2 FOR UPDATE",
                &[&board.as_uuid(), &item.as_uuid()],
            )?
            .get(0);
        Some((*item, group))
    } else {
        None
    };
    let group = config
        .group_id
        .clone()
        .unwrap_or_else(|| format!("import-items-{}", import.simple()));
    if config.group_id.is_none() && chosen.iter().any(|(_, item)| item.is_none()) {
        tx.execute(
            "UPDATE board_groups SET position=position+1 WHERE board_id=$1",
            &[&board.as_uuid()],
        )?;
        tx.execute(
            "INSERT INTO board_groups(board_id,id,name,position,active,colour)
             VALUES($1,$2,'Imported items',0,true,'#579bfc')",
            &[&board.as_uuid(), &group],
        )?;
        check_active_group_limit(tx, board).map_err(|error| match error {
            ReorderError::Database(error) => ItemImportError::Database(error),
            ReorderError::TooLarge => {
                rejected("This import would exceed the board's active group limit.")
            }
            _ => ItemImportError::Conflict(STALE_BOARD.into()),
        })?;
    }
    if !chosen.is_empty() || !prepared.columns.is_empty() {
        if single_update.is_none() {
            tx.execute(
                "UPDATE boards SET revision=revision+1 WHERE id=$1",
                &[&board.as_uuid()],
            )?;
        }
        for column in prepared.columns {
            let position: i64 = tx
                .query_one(
                    "SELECT count(*) FROM board_columns WHERE board_id=$1 AND state=0",
                    &[&board.as_uuid()],
                )?
                .get(0);
            let revision = scoped_board_revision(tx, board, true)?;
            create_column(
                tx,
                board,
                &CreateColumn {
                    id: column.id,
                    board_revision: revision,
                    column_revision: 0,
                    title: column.title,
                    kind: ColumnKind::Text,
                    position,
                    width: 180,
                    button: None,
                    auto_number: None,
                    progress_tracking: None,
                    formula: None,
                    mirror: None,
                    extraction: None,
                    done_status_labels: None,
                    labels: None,
                },
            )
            .map_err(column_error)?;
        }
        for label in prepared.labels {
            status::save_status_label(
                tx,
                board,
                label.column,
                &label.key,
                Some(&label.name),
                Some("#579bfc"),
            )
            .map_err(status_error)?;
        }
    }
    for (row, existing) in chosen {
        let item = if let Some(item) = existing {
            let current = current_item(tx, board, item).map_err(item_error)?;
            history::rename_item(
                tx,
                board,
                item,
                current.revision,
                &row.name,
                actor,
                actor_name,
                history::RenameAutomation::Apply,
            )
            .map_err(rename_error)?;
            receipt.updated += 1;
            item
        } else {
            let identity = stable_id(tx, import, &format!("row:{}", row.number))?;
            let item = ItemId::new(identity)
                .ok_or_else(|| rejected("Could not allocate an imported item identity."))?;
            let saved = create_group_item(tx, board, &group, item, actor, &row.name)
                .map_err(created_item_error)?;
            if !saved.created {
                return Err(ItemImportError::Conflict(STALE_BOARD.into()));
            }
            receipt.added += 1;
            item
        };
        for (column, value) in row.values {
            let revision = current_item(tx, board, item).map_err(item_error)?.revision;
            let (accepted, previous) =
                save_cell(tx, board, column, item, revision, value).map_err(column_error)?;
            let before = event_values(&previous);
            let after = event_values(&accepted.value);
            // ItemCreated evaluates the complete initial snapshot and enqueues
            // its populated columns. Existing items use normal field events.
            if existing.is_some() && before != after {
                automation::apply(
                    tx,
                    board,
                    item,
                    automation::Event::column_values_changed(
                        actor,
                        &column.to_string(),
                        before,
                        after,
                        Some(format!("cell:{column}:{}", accepted.revision)),
                    ),
                )
                .map_err(engine_error)?;
            }
            let durable = current_cell(tx, board, column, item).map_err(column_error)?;
            history::record_cell_change(
                tx,
                board,
                column,
                item,
                durable.revision,
                accepted.was_created(),
                &previous,
                &durable.value,
                actor,
                actor_name,
            )
            .map_err(column_error)?;
        }
        if existing.is_none() {
            automation::apply(tx, board, item, automation::Event::item_created(actor))
                .map_err(engine_error)?;
        }
    }
    if let Some((item, original_group)) = single_update {
        // A field edit can move the item through an automation.
        let stayed_in_group: bool = tx
            .query_one(
                "SELECT group_id=$3 FROM board_items WHERE board_id=$1 AND id=$2",
                &[&board.as_uuid(), &item.as_uuid(), &original_group],
            )?
            .get(0);
        if stayed_in_group {
            receipt.updated_item = Some(item.as_uuid());
        } else {
            tx.execute(
                "UPDATE boards SET revision=revision+1 WHERE id=$1",
                &[&board.as_uuid()],
            )?;
        }
    }
    Ok(receipt)
}
