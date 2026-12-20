use crate::{BoardId, ItemId, automation, columns, history, store};
use postgres::Transaction;
use uuid::Uuid;

/// How a cell write participates in the item's history and automation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellSaveMode {
    /// A normal field edit: run column rules triggered by the change, then
    /// record the original-to-final activity against the settled value.
    Apply,
    /// An initial value while an item is being created. The enclosing
    /// `ItemCreated` event evaluates automation from the complete snapshot;
    /// `history` controls whether the initial cell value records activity.
    Create { history: bool },
}

/// The settled cell after every automatic effect ran, plus the value it replaced.
pub struct CellSaveOutcome {
    pub cell: store::TypedCell,
    pub previous: store::CellValue,
    /// Whether this write created the cell or changed its settled value.
    pub changed: bool,
}

#[derive(Debug)]
pub enum CellSaveError {
    Cell(store::ColumnError),
    AutomationRejected(String),
    Database(postgres::Error),
}

impl From<store::ColumnError> for CellSaveError {
    fn from(error: store::ColumnError) -> Self {
        match error {
            store::ColumnError::Database(error) => Self::Database(error),
            error => Self::Cell(error),
        }
    }
}

impl From<automation::EngineError> for CellSaveError {
    fn from(error: automation::EngineError) -> Self {
        match error {
            automation::EngineError::Rejected(message) => Self::AutomationRejected(message),
            automation::EngineError::Database(error) => Self::Database(error),
        }
    }
}

impl From<postgres::Error> for CellSaveError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Debug)]
pub enum ExtractionSaveError {
    Extraction(store::ExtractionError),
    Cell(store::ColumnError),
    AutomationRejected(String),
    Database(postgres::Error),
}

impl From<store::ExtractionError> for ExtractionSaveError {
    fn from(error: store::ExtractionError) -> Self {
        match error {
            store::ExtractionError::Database(error) => Self::Database(error),
            store::ExtractionError::Cell(store::ColumnError::Database(error)) => {
                Self::Database(error)
            }
            error => Self::Extraction(error),
        }
    }
}

impl From<CellSaveError> for ExtractionSaveError {
    fn from(error: CellSaveError) -> Self {
        match error {
            CellSaveError::Cell(error) => Self::Cell(error),
            CellSaveError::AutomationRejected(message) => Self::AutomationRejected(message),
            CellSaveError::Database(error) => Self::Database(error),
        }
    }
}

/// The accepted status cell, the value it replaced and whether it settled differently.
pub struct StatusSaveOutcome {
    pub cell: columns::Cell,
    pub previous: Option<String>,
    pub changed: bool,
}

#[derive(Debug)]
pub enum StatusSaveError {
    Status(columns::Error),
    AutomationRejected(String),
    Database(postgres::Error),
}

impl From<columns::Error> for StatusSaveError {
    fn from(error: columns::Error) -> Self {
        Self::Status(error)
    }
}

impl From<automation::EngineError> for StatusSaveError {
    fn from(error: automation::EngineError) -> Self {
        match error {
            automation::EngineError::Rejected(message) => Self::AutomationRejected(message),
            automation::EngineError::Database(error) => Self::Database(error),
        }
    }
}

impl From<postgres::Error> for StatusSaveError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

/// Apply an authorized typed scalar to one item in the caller's transaction.
///
/// The caller owns access checks, wire translation, the outer transaction and
/// post-commit publication. The accepted value is settled through its automatic
/// effects, then the original-to-final change is recorded once against the
/// durable post-automation cell.
#[allow(clippy::too_many_arguments)]
pub fn save_cell(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected_revision: i64,
    value: store::CellValue,
    actor: Uuid,
    actor_name: &str,
    mode: CellSaveMode,
) -> Result<CellSaveOutcome, CellSaveError> {
    let (accepted, previous) = store::save_cell(tx, board, column, item, expected_revision, value)?;
    settle_cell(
        tx, board, column, item, actor, actor_name, accepted, previous, mode,
    )
}

/// Save an extracted text value through the same settle and activity sequence.
///
/// Extraction keeps its dedicated revision checks; the accepted value then
/// follows the ordinary cell change path.
#[allow(clippy::too_many_arguments)]
pub fn save_extracted_cell(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected_revision: i64,
    expected_column_revision: i64,
    text: &str,
    actor: Uuid,
    actor_name: &str,
) -> Result<CellSaveOutcome, ExtractionSaveError> {
    let (accepted, previous) = store::save_extracted_value(
        tx,
        board,
        item,
        column,
        expected_revision,
        expected_column_revision,
        text,
    )?;
    Ok(settle_cell(
        tx,
        board,
        column,
        item,
        actor,
        actor_name,
        accepted,
        previous,
        CellSaveMode::Apply,
    )?)
}

#[allow(clippy::too_many_arguments)]
fn settle_cell(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    actor: Uuid,
    actor_name: &str,
    accepted: store::TypedCell,
    previous: store::CellValue,
    mode: CellSaveMode,
) -> Result<CellSaveOutcome, CellSaveError> {
    let created = accepted.was_created();
    if mode == CellSaveMode::Apply {
        let before = automation_values(&previous);
        let after = automation_values(&accepted.value);
        if before != after {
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
            )?;
        }
    }
    let record_history = matches!(
        mode,
        CellSaveMode::Apply | CellSaveMode::Create { history: true }
    );
    if !record_history {
        let changed = created || previous != accepted.value;
        return Ok(CellSaveOutcome {
            cell: accepted,
            previous,
            changed,
        });
    }
    let durable = store::current_cell(tx, board, column, item)?;
    history::record_cell_change(
        tx,
        board,
        column,
        item,
        durable.revision,
        created,
        &previous,
        &durable.value,
        actor,
        actor_name,
    )?;
    let changed = created || previous != durable.value;
    Ok(CellSaveOutcome {
        cell: durable.with_accepted_scale(&accepted),
        previous,
        changed,
    })
}

/// Save a status value through the legacy navigation route's whole sequence.
///
/// `operation_id` keeps a retried bulk edit on its original automation identity.
/// Activity and the returned cell observe the value after automatic effects.
#[allow(clippy::too_many_arguments)]
pub fn save_status_cell(
    tx: &mut Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    expected_revision: i64,
    value: Option<String>,
    actor: Uuid,
    actor_name: &str,
    operation_id: Option<Uuid>,
) -> Result<StatusSaveOutcome, StatusSaveError> {
    let (mut row, previous, source) = if let Some(operation_id) = operation_id {
        columns::set_status_with_operation(
            tx,
            board,
            column,
            item,
            expected_revision,
            value,
            actor,
            operation_id,
        )?
    } else {
        let (row, previous) =
            columns::set_status_with_previous(tx, board, column, item, expected_revision, value)?;
        let source = format!("status:{}", row.revision);
        (row, previous, source)
    };
    if previous != row.value {
        automation::apply(
            tx,
            board,
            item,
            automation::Event::column_changed(
                actor,
                &column.to_string(),
                previous.clone(),
                row.value.clone(),
                Some(source),
            ),
        )?;
        row = columns::read_status_cell(tx, board, column, item)?;
    }
    history::record_status_change(
        tx,
        board,
        column,
        item,
        row.revision,
        previous.as_deref(),
        row.value.as_deref(),
        actor,
        actor_name,
    )?;
    let changed = previous != row.value;
    Ok(StatusSaveOutcome {
        cell: row,
        previous,
        changed,
    })
}

/// The scalar values an automation event observes for a typed cell.
///
/// This is the accepted in-memory spelling, including every value of a
/// multi-value cell, rather than the single display projection.
fn automation_values(value: &store::CellValue) -> Vec<String> {
    match value {
        store::CellValue::ConnectBoards(value) | store::CellValue::Dependency(value) => value
            .links
            .iter()
            .map(|link| link.item_id.to_string())
            .collect(),
        store::CellValue::Files(count) => {
            if *count > 0 {
                vec!["files".into()]
            } else {
                Vec::new()
            }
        }
        store::CellValue::Text(value)
        | store::CellValue::ExtractInfo(value)
        | store::CellValue::Status(value)
        | store::CellValue::Number(value)
        | store::CellValue::Rating(value)
        | store::CellValue::Hour(value)
        | store::CellValue::ColorPicker(value) => value.iter().cloned().collect(),
        store::CellValue::WorldClock(value) => value.iter().cloned().collect(),
        store::CellValue::LongText(value) => value
            .iter()
            .filter(|value| !value.is_empty())
            .cloned()
            .collect(),
        store::CellValue::Checkbox(value) => value.iter().map(bool::to_string).collect(),
        store::CellValue::Date(value) => value
            .iter()
            .flat_map(|value| std::iter::once(value.date.clone()).chain(value.time.clone()))
            .collect(),
        store::CellValue::Link(value) => value
            .iter()
            .flat_map(|value| {
                [
                    value.url().to_owned(),
                    value.label().unwrap_or("").to_owned(),
                ]
            })
            .collect(),
        store::CellValue::Email(value) => value
            .iter()
            .flat_map(|value| {
                std::iter::once(value.address().to_owned()).chain(value.label().map(str::to_owned))
            })
            .collect(),
        store::CellValue::Phone(value) => value
            .iter()
            .flat_map(|value| {
                std::iter::once(value.number().to_owned()).chain(value.country().map(str::to_owned))
            })
            .collect(),
        store::CellValue::Country(value) => value
            .iter()
            .flat_map(|value| {
                std::iter::once(value.code().to_owned())
                    .chain(std::iter::once(value.name().to_owned()))
            })
            .collect(),
        store::CellValue::Week(value) => value.iter().cloned().collect(),
        store::CellValue::Location(value) => value
            .iter()
            .flat_map(|value| {
                [
                    value.address().to_owned(),
                    value.latitude().to_owned(),
                    value.longitude().to_owned(),
                ]
            })
            .collect(),
        store::CellValue::Timeline(value) => value
            .iter()
            .flat_map(|value| [value.start().to_owned(), value.end().to_owned()])
            .collect(),
        store::CellValue::Doc(value) => value
            .iter()
            .flat_map(|value| [value.title().to_owned(), value.html().to_owned()])
            .collect(),
        store::CellValue::Vote(value) => value
            .iter()
            .flat_map(|value| value.voters().iter().cloned())
            .collect(),
        store::CellValue::ItemId(value) => vec![value.clone()],
        store::CellValue::CreationLog(_)
        | store::CellValue::LastUpdated(_)
        | store::CellValue::ProgressTracking(_)
        | store::CellValue::Formula(_)
        | store::CellValue::Mirror(_)
        | store::CellValue::TimeTracking(_) => Vec::new(),
        store::CellValue::AutoNumber(value) => vec![value.clone()],
        store::CellValue::Button(value) => vec![value.clone()],
        store::CellValue::People(value) => value
            .iter()
            .flat_map(|value| value.people().iter().cloned())
            .collect(),
        store::CellValue::Dropdown(value) => value
            .iter()
            .flat_map(|value| value.label_ids().iter().cloned())
            .collect(),
        store::CellValue::Tags(value) => value
            .iter()
            .flat_map(|value| value.tags().iter().cloned())
            .collect(),
    }
}
