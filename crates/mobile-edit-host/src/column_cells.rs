//! Authorized typed column operations for the one shared board screen.
use crate::{ApiError, ApiResult, access, read_json, read_json_limit};
use boardcraft_board::{BoardId, ItemId, automation, history, store};
use boardcraft_mobile_edit_client::{
    AutoNumberSettings, BoardColumn, ButtonColumnSettings, CellEdit, CellValue, ChangeTimeSession,
    ColumnKind, ColumnState, ColumnTable, CountryValue, CreateColumn, DateValue, DocValue,
    DropdownOption, DropdownValue, EmailValue, FormulaScope, FormulaSettings, FormulaValue,
    ItemAuditStamp, LinkValue, LocationValue, MirrorBoardChoice, MirrorColumnChoice, MirrorNumbers,
    MirrorSettings, MirrorTarget, MirrorValue, MirroredValue, PeopleValue, PhoneValue,
    ProgressTrackingSettings, ProgressWeight, ReorderColumns, SaveDropdownOptions, SetColumnState,
    StatusCompletionLabel, TagsValue, TimeSessionAction, TimeTrackingValue, TimelineValue,
    TrackedHistory, TrackedSession, TypedCell, UserDateFormat, UserPresentation, UserTimeFormat,
    UserWeekStart, VoteValue,
};
use boardcraft_mobile_edit_client::{
    ExtractionAvailability, ExtractionMode, ExtractionRequest, ExtractionResult,
    ExtractionSettings, SaveExtractedValue,
};
use postgres::Client;
use std::collections::{HashMap, HashSet};
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn tags(
    db: &mut Client,
    req: &dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult<ApiError> {
    let actor = actor?;
    if req.method() != &Method::Get {
        return Err(405.into());
    }
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let board = path
        .strip_prefix("/navigation/tags/")
        .and_then(|id| id.parse().ok())
        .and_then(BoardId::new)
        .ok_or(404u16)?;
    let query = crate::directory::search_text(query)?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(&mut tx, &account, board, access::Operation::SelectedRead)?;
    let scope = access::list_tag_source_boards(&mut tx, &account, board)?;
    let tags = store::list_tags(&mut tx, &scope, &query).map_err(error)?;
    tx.commit().map_err(|_| 503u16)?;
    Ok((serde_json::to_vec(&tags).map_err(|_| 503u16)?, None))
}

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult<ApiError> {
    let actor = actor?;
    let (path, query) = path
        .split_once('?')
        .map_or((path, None), |(path, query)| (path, Some(query)));
    if path == "/navigation/columns/extraction-availability" {
        if req.method() != &Method::Get || query.is_some() {
            return Err(404.into());
        }
        let mut tx = db.transaction().map_err(|_| 503u16)?;
        let account = actor.resolve(&mut tx)?;
        if account.role.is_read_only() {
            return Err(403.into());
        }
        tx.commit().map_err(|_| 503u16)?;
        let availability = ExtractionAvailability {
            ai_configured: false,
            message: store::EXTRACTION_NOT_CONFIGURED_MESSAGE.into(),
        };
        return Ok((serde_json::to_vec(&availability).map_err(|_| 503u16)?, None));
    }
    if query.is_some() && !path.ends_with("/time-sessions") {
        return Err(404.into());
    }
    let mut parts = path.trim_start_matches("/navigation/columns/").split('/');
    let board = parts
        .next()
        .and_then(|id| id.parse().ok())
        .and_then(BoardId::new)
        .ok_or(404u16)?;
    enum Action {
        Read,
        ReadStructure { retained: bool },
        MirrorChoices(Uuid),
        TimeHistory(Uuid, ItemId),
        ChangeTime(Uuid, ItemId, ChangeTimeSession),
        RunExtraction(Uuid, ItemId, ExtractionRequest),
        SaveExtraction(Uuid, ItemId, SaveExtractedValue),
        Create(CreateColumn),
        Reorder(ReorderColumns),
        State(Uuid, SetColumnState),
        Options(Uuid, SaveDropdownOptions),
        Save(Uuid, ItemId, CellEdit),
        Run(Uuid, ItemId, Uuid),
    }
    let action = match (req.method(), parts.next(), parts.next(), parts.next()) {
        (&Method::Get, None, None, None) => Action::Read,
        (&Method::Get, Some("structure"), None, None) => Action::ReadStructure { retained: false },
        (&Method::Get, Some("structure"), Some("selection"), None) => {
            Action::ReadStructure { retained: true }
        }
        (&Method::Get, Some(connection), Some("mirror-choices"), None) => {
            Action::MirrorChoices(connection.parse().map_err(|_| 404u16)?)
        }
        (&Method::Get, Some(column), Some(item), Some("time-sessions"))
            if parts.next().is_none() =>
        {
            Action::TimeHistory(
                column.parse().map_err(|_| 404u16)?,
                item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
            )
        }
        (&Method::Post, Some(column), Some(item), Some("time-sessions"))
            if query.is_none() && parts.next().is_none() =>
        {
            Action::ChangeTime(
                column.parse().map_err(|_| 404u16)?,
                item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
                read_json(req)?,
            )
        }
        (&Method::Post, Some(column), Some(item), Some("run-extraction"))
            if parts.next().is_none() =>
        {
            Action::RunExtraction(
                column.parse().map_err(|_| 404u16)?,
                item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
                read_json(req)?,
            )
        }
        (&Method::Put, Some(column), Some(item), Some("extracted-value"))
            if parts.next().is_none() =>
        {
            Action::SaveExtraction(
                column.parse().map_err(|_| 404u16)?,
                item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
                read_json_limit(req, 1_200_000)?,
            )
        }
        (&Method::Post, None, None, None) => Action::Create(read_json(req)?),
        (&Method::Post, Some("order"), None, None) => Action::Reorder(read_json(req)?),
        (&Method::Post, Some(column), Some("state"), None) => {
            Action::State(column.parse().map_err(|_| 404u16)?, read_json(req)?)
        }
        (&Method::Put, Some(column), Some("options"), None) => {
            Action::Options(column.parse().map_err(|_| 404u16)?, read_json(req)?)
        }
        (&Method::Put, Some(column), Some(item), None) => Action::Save(
            column.parse().map_err(|_| 404u16)?,
            item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
            read_json_limit(req, 1_200_000)?,
        ),
        (&Method::Post, Some(column), Some(item), Some("run")) => Action::Run(
            column.parse().map_err(|_| 404u16)?,
            item.parse().ok().and_then(ItemId::new).ok_or(404u16)?,
            {
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Press {
                    click_id: Uuid,
                }
                read_json::<Press>(req)?.click_id
            },
        ),
        _ => return Err(404.into()),
    };
    // Accepted value writes name one item so peers update only that item;
    // structural column writes refresh the board. Reads and extraction
    // previews keep the feed quiet.
    let change_kind = match &action {
        Action::Save(..)
        | Action::Run(..)
        | Action::ChangeTime(..)
        | Action::SaveExtraction(..) => {
            Some(boardcraft_mobile_edit_client::ChangeKind::CellChanged)
        }
        Action::Create(_) | Action::Reorder(_) | Action::State(..) | Action::Options(..) => {
            Some(boardcraft_mobile_edit_client::ChangeKind::BoardChanged)
        }
        _ => None,
    };
    let changed_item = match &action {
        Action::Save(_, item, _)
        | Action::Run(_, item, _)
        | Action::ChangeTime(_, item, _)
        | Action::RunExtraction(_, item, _)
        | Action::SaveExtraction(_, item, _) => Some(item.as_uuid()),
        _ => None,
    };
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(
        &mut tx,
        &account,
        board,
        match &action {
            Action::Read
            | Action::ReadStructure { .. }
            | Action::MirrorChoices(_)
            | Action::TimeHistory(..) => access::Operation::SelectedRead,
            Action::Create(_) | Action::Reorder(_) | Action::State(..) | Action::Options(..) => {
                access::Operation::SelectedOwner
            }
            Action::Save(..)
            | Action::Run(..)
            | Action::ChangeTime(..)
            | Action::RunExtraction(..)
            | Action::SaveExtraction(..) => access::Operation::SelectedWrite,
        },
    )?;
    let structure = matches!(change_kind,Some(boardcraft_mobile_edit_client::ChangeKind::BoardChanged))
        .then(||crate::activity::Structure::capture(&mut tx,board.as_uuid())).transpose()?;
    let mut changed_cell = None;
    let body = match action {
        Action::Read => table(
            &mut tx,
            board,
            account.id,
            account.role == boardcraft_account::Role::Owner,
        ),
        Action::ReadStructure { retained } => {
            let columns = if retained {
                store::read_selection_columns(&mut tx, board)
            } else {
                store::read_column_structure(&mut tx, board)
            }
            .map_err(error)?;
            let table = project_table(
                &mut tx,
                board,
                account.id,
                account.role == boardcraft_account::Role::Owner,
                columns,
                false,
            )?;
            serde_json::to_vec(&table).map_err(|_| ApiError::Status(503))
        }
        Action::MirrorChoices(connection) => {
            let choices = read_mirror_choices(&mut tx, board, account.id, connection)?;
            serde_json::to_vec(&choices).map_err(|_| ApiError::Status(503))
        }
        Action::TimeHistory(column, item) => {
            let offset = match query {
                None => 0,
                Some(query) => query
                    .strip_prefix("offset=")
                    .and_then(|offset| offset.parse::<i32>().ok())
                    .and_then(|offset| u32::try_from(offset).ok())
                    .ok_or(ApiError::TimeTrackingRejected(
                        422,
                        "Choose a valid session offset.",
                    ))?,
            };
            let history = read_time_history(&mut tx, board, item, column, offset)?;
            serde_json::to_vec(&history).map_err(|_| ApiError::Status(503))
        }
        Action::ChangeTime(column, item, input) => {
            let actor_name = crate::history_actor_name(&mut tx, account.id)?;
            let change = store::ChangeTimeSession {
                session_id: input.session_id,
                action: match input.action {
                    TimeSessionAction::Start => store::TimeSessionAction::Start,
                    TimeSessionAction::Stop => store::TimeSessionAction::Stop,
                    TimeSessionAction::Add => store::TimeSessionAction::Add,
                    TimeSessionAction::Edit => store::TimeSessionAction::Edit,
                    TimeSessionAction::Remove => store::TimeSessionAction::Remove,
                },
                expected_revision: input.expected_revision,
                start: input.start,
                end: input.end,
            };
            let cell = store::change_time_session(
                &mut tx,
                board,
                item,
                column,
                account.id,
                &actor_name,
                &change,
            )
            .map_err(time_tracking_error)?;
            serde_json::to_vec(&cell_with_actor(
                cell,
                account.id,
                &AuditPresentation::default(),
            ))
            .map_err(|_| ApiError::Status(503))
        }
        Action::RunExtraction(column, item, input) => {
            let result = store::run_extraction(
                &mut tx,
                board,
                item,
                column,
                input.expected_revision,
                input.expected_column_revision,
            )
            .map_err(extraction_error)?;
            serde_json::to_vec(&ExtractionResult {
                text: result.text,
                found: result.found,
                item_revision: result.item_revision,
                column_revision: result.column_revision,
                source_name: result.source_name,
            })
            .map_err(|_| ApiError::Status(503))
        }
        Action::SaveExtraction(column, item, input) => {
            let saved = store::save_extracted_value(
                &mut tx,
                board,
                item,
                column,
                input.expected_revision,
                input.expected_column_revision,
                &input.text,
            )
            .map_err(extraction_error)?;
            let cell = finish_cell_save(&mut tx, board, column, item, account.id, saved)?;
            serde_json::to_vec(&cell).map_err(|_| ApiError::Status(503))
        }
        Action::Create(input) => {
            let config = input.connection_config.clone();
            let preserve_text = input.preserve_text_on_connect;
            let button = input.button.clone();
            if let Some(mirror) = &input.mirror {
                validate_mirror_visibility(&mut tx, account.id, input.kind, mirror)?;
            }
            if config.is_some() && input.kind != ColumnKind::ConnectBoards {
                return Err(422.into());
            }
            if let Some(config) = &config {
                if config.board_ids.len() > 50
                    || config.board_ids.iter().any(Uuid::is_nil)
                    || config
                        .board_ids
                        .iter()
                        .collect::<std::collections::HashSet<_>>()
                        .len()
                        != config.board_ids.len()
                {
                    return Err(422.into());
                }
                let mut targets = config.board_ids.clone();
                targets.sort_unstable();
                for target in targets {
                    access::authorize(
                        &mut tx,
                        &account,
                        BoardId::new(target).ok_or(422u16)?,
                        access::Operation::SelectedRead,
                    )?;
                }
            }
            let input = store::CreateColumn {
                id: input.id,
                board_revision: input.board_revision,
                column_revision: input.column_revision,
                title: input.title,
                kind: to_kind(input.kind),
                position: input.position,
                width: input.width,
                button: button
                    .map(|button| store::ButtonColumnSettings::new(button.text, button.color)),
                auto_number: input.auto_number.map(|settings| store::AutoNumberSettings {
                    across_board: settings.across_board,
                    descending: settings.descending,
                    prefix: settings.prefix,
                }),
                progress_tracking: input
                    .progress_tracking
                    .map(to_progress_tracking)
                    .transpose()?,
                done_status_labels: input.done_status_labels,
                labels: input.labels.map(|labels| {
                    labels
                        .into_iter()
                        .map(|label| store::ColumnLabelInput {
                            id: label.id,
                            name: label.name,
                            color: label.color,
                            position: label.position,
                            state: label.state,
                            is_done: label.is_done,
                        })
                        .collect()
                }),
                formula: input.formula.map(to_formula_settings),
                mirror: input.mirror.map(to_mirror_settings),
                extraction: input.extraction.map(to_extraction_settings),
            };
            if let Some(config) = config {
                store::configure_connections(
                    &mut tx,
                    board,
                    &input,
                    &store::ConnectionConfig::new(config.board_ids, config.allow_multiple),
                    preserve_text,
                )
                .map_err(error)?;
            } else {
                store::create_column(&mut tx, board, &input).map_err(error)?;
            }
            table(&mut tx, board, account.id, true)
        }
        Action::Reorder(input) => {
            store::reorder_columns(&mut tx, board, input.board_revision, &input.column_ids)
                .map_err(error)?;
            table(&mut tx, board, account.id, true)
        }
        Action::State(column, input) => {
            let target = match input.state {
                ColumnState::Active => store::ColumnState::Active,
                ColumnState::Hidden => store::ColumnState::Hidden,
                ColumnState::Deleted => store::ColumnState::Deleted,
            };
            store::change_column_state(&mut tx, board, column, input.board_revision, target)
                .map_err(error)?;
            table(&mut tx, board, account.id, true)
        }
        Action::Options(column, input) => {
            let labels = input
                .labels
                .into_iter()
                .map(|label| store::DropdownOption {
                    id: label.id,
                    name: label.name,
                    color: label.color,
                    position: label.position,
                    archived: label.archived,
                })
                .collect::<Vec<_>>();
            store::save_dropdown_options(
                &mut tx,
                board,
                column,
                input.board_revision,
                input.column_revision,
                &labels,
            )
            .map_err(error)?;
            table(&mut tx, board, account.id, true)
        }
        Action::Save(column, item, input) => {
            // Connect boards must use its dedicated revision and eligibility operation.
            if matches!(
                input.value,
                CellValue::ConnectBoards(_) | CellValue::Dependency(_)
            ) {
                return Err(422.into());
            }
            let value = match &input.value {
                CellValue::Vote(Some(vote)) => {
                    let mut voters = vote.voters().to_vec();
                    let actor = account.id.to_string();
                    if vote.checked() {
                        if !voters.contains(&actor) {
                            voters.push(actor);
                        }
                    } else {
                        voters.retain(|voter| voter != &actor);
                    }
                    store::CellValue::Vote(Some(store::VoteValue::new(voters)))
                }
                _ => to_value(input.value)?,
            };
            let value = authorize_value(&mut tx, board, column, item, account.role, value)?;
            let saved = store::save_cell(&mut tx, board, column, item, input.revision, value)
                .map_err(error)?;
            let cell = finish_cell_save(&mut tx, board, column, item, account.id, saved)?;
            let body = serde_json::to_vec(&cell).map_err(|_| ApiError::Status(503));
            changed_cell = Some(cell);
            body
        }
        Action::Run(column, item, click) => {
            let outcome = automation::press_button(&mut tx, board, column, item, account.id, click)
                .map_err(|error| match error {
                    automation::ButtonError::AutomationRequired => {
                        ApiError::ButtonAutomationRequired
                    }
                    automation::ButtonError::InvalidClick => ApiError::Status(422),
                    automation::ButtonError::Missing => ApiError::Status(404),
                    automation::ButtonError::Engine(automation::EngineError::Rejected(message)) => {
                        log::warn!("button rejected: {message}");
                        ApiError::Status(422)
                    }
                    automation::ButtonError::Engine(automation::EngineError::Database(error)) => {
                        log::error!("button automation sqlstate={:?}", error.code());
                        ApiError::Status(503)
                    }
                })?;
            serde_json::to_vec(&outcome).map_err(|_| ApiError::Status(503))
        }
    }?;
    if let Some(before)=structure {before.record(&mut tx,account.id)?;}
    tx.commit().map_err(|_| 503u16)?;
    if let Some(saved) = changed_cell {
        hub.publish_cell(db, board.as_uuid(), saved, body.len());
    } else if let Some(kind) = change_kind {
        hub.publish_board(db, kind, board.as_uuid(), changed_item.unwrap_or_default());
    }
    Ok((body, None))
}

pub(super) fn finish_cell_save(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    actor: Uuid,
    (accepted, previous): (store::TypedCell, store::CellValue),
) -> Result<TypedCell, ApiError> {
    let actor_name = crate::history_actor_name(tx, actor)?;
    let before_values = values(&previous);
    let after_values = values(&accepted.value);
    if before_values != after_values {
        automation::apply(
            tx,
            board,
            item,
            automation::Event::column_values_changed(
                actor,
                &column.to_string(),
                before_values,
                after_values,
                Some(format!("cell:{column}:{}", accepted.revision)),
            ),
        )
        .map_err(|error| match error {
            automation::EngineError::Rejected(message) => {
                log::warn!("automation rejected: {message}");
                422u16
            }
            automation::EngineError::Database(error) => {
                log::error!("cell automation sqlstate={:?}", error.code());
                503u16
            }
        })?;
    }
    let durable = store::current_cell(tx, board, column, item).map_err(error)?;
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
        &actor_name,
    )
    .map_err(error)?;
    Ok(cell_with_actor(
        durable.with_accepted_scale(&accepted),
        actor,
        &AuditPresentation::default(),
    ))
}

fn extraction_error(failure: store::ExtractionError) -> ApiError {
    match failure {
        store::ExtractionError::Missing(message) => ApiError::ExtractionRejected(404, message),
        store::ExtractionError::Invalid(message) => ApiError::ExtractionRejected(422, message),
        store::ExtractionError::Conflict(message) => ApiError::ExtractionRejected(409, message),
        store::ExtractionError::Unavailable(message) => ApiError::ExtractionUnavailable(message),
        store::ExtractionError::Cell(store::ColumnError::TextLimit) => {
            ApiError::ExtractionRejected(422, "Text cells support up to 100,000 characters.")
        }
        store::ExtractionError::Cell(failure) => error(failure),
        store::ExtractionError::Database(error) => {
            log::error!("extraction sqlstate={:?}", error.code());
            ApiError::Status(503)
        }
    }
}

fn read_time_history(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    item: ItemId,
    column: Uuid,
    offset: u32,
) -> Result<TrackedHistory, ApiError> {
    let history = store::read_time_tracking_history(tx, board, item, column, offset)
        .map_err(time_tracking_error)?;
    let ids: Vec<_> = history
        .sessions
        .iter()
        .map(|session| session.actor_id)
        .collect();
    let names = account_names(tx, &ids)?;
    Ok(TrackedHistory {
        sessions: history
            .sessions
            .into_iter()
            .map(|session| TrackedSession {
                id: session.id,
                actor_id: session.actor_id,
                actor_name: names
                    .get(&session.actor_id)
                    .cloned()
                    .unwrap_or_else(|| "Unknown source person".into()),
                started_at: session.started_at,
                ended_at: session.ended_at,
                revision: session.revision,
                edited: session.edited,
            })
            .collect(),
        has_more: history.has_more,
    })
}

fn time_tracking_error(error: store::TimeTrackingError) -> ApiError {
    match error {
        store::TimeTrackingError::Missing(message) => ApiError::TimeTrackingRejected(404, message),
        store::TimeTrackingError::Invalid(message) => ApiError::TimeTrackingRejected(422, message),
        store::TimeTrackingError::Conflict(message) => ApiError::TimeTrackingRejected(409, message),
        store::TimeTrackingError::Database(error) => {
            log::error!("time tracking sqlstate={:?}", error.code());
            ApiError::Status(503)
        }
    }
}

fn table(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    actor_id: Uuid,
    can_manage: bool,
) -> Result<Vec<u8>, ApiError> {
    serde_json::to_vec(&read_table(tx, board, actor_id, can_manage, None)?)
        .map_err(|_| ApiError::Status(503))
}

/// Reuse the authorized column mapping and masking for the linked-item preview.
/// Only its active columns and target row leave this boundary; Connect values
/// use the full 100-link read rather than the grid's five-chip summary.
pub(super) fn read_table(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    actor_id: Uuid,
    can_manage: bool,
    preview_item: Option<ItemId>,
) -> Result<ColumnTable, ApiError> {
    let mut read = match preview_item {
        Some(item) => store::read_column_window(tx, board, &[item.as_uuid()]),
        None => store::read_columns(tx, board),
    }
    .map_err(error)?;
    if let Some(item) = preview_item {
        read.hidden_columns.clear();
        for cell in &mut read.cells {
            let connection: fn(store::ConnectionCell) -> store::CellValue = match cell.value {
                store::CellValue::ConnectBoards(_) => store::CellValue::ConnectBoards,
                store::CellValue::Dependency(_) => store::CellValue::Dependency,
                _ => continue,
            };
            let value = store::read_connection_cell(tx, board, cell.column_id, item)
                .map_err(crate::connections::error)?;
            cell.revision = value.item_revision;
            cell.value = connection(value);
        }
    }
    project_table(tx, board, actor_id, can_manage, read, false)
}

pub(super) fn read_search_table(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    actor_id: Uuid,
    items: &[Uuid],
) -> Result<ColumnTable, ApiError> {
    let table = store::read_search_columns(tx, board, items).map_err(error)?;
    project_table(tx, board, actor_id, false, table, true)
}

pub(super) fn project_table(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    actor_id: Uuid,
    can_manage: bool,
    mut read: store::ColumnTable,
    limit_to_visible_targets: bool,
) -> Result<ColumnTable, ApiError> {
    let mut mirror_targets: Vec<_> = read
        .columns
        .iter()
        .chain(&read.hidden_columns)
        .filter_map(|column| column.mirror.as_ref())
        .flat_map(|settings| settings.targets.iter().map(|target| target.board_id))
        .collect();
    mirror_targets.sort_unstable();
    mirror_targets.dedup();
    let mirror_visible: Vec<_> = access::visible_mirror_boards(tx, actor_id, &mirror_targets)?
        .into_iter()
        .map(|board| board.id)
        .collect();
    if read
        .cells
        .iter()
        .any(|cell| matches!(cell.value, store::CellValue::Mirror(_)))
    {
        store::hydrate_mirror_cells(tx, board, &mirror_visible, &read.columns, &mut read.cells)
            .map_err(error)?;
    }
    for column in read.columns.iter_mut().chain(&mut read.hidden_columns) {
        if !can_manage {
            column.mirror = None;
        } else if let Some(settings) = &mut column.mirror {
            settings
                .targets
                .retain(|target| mirror_visible.contains(&target.board_id));
        }
    }

    let mut target_ids: Vec<_> =
        read.columns
            .iter()
            .chain(&read.hidden_columns)
            .filter_map(|column| column.connection_config.as_ref())
            .flat_map(|config| config.board_ids.iter().copied())
            .chain(read.cells.iter().flat_map(|cell| {
                match &cell.value {
                    store::CellValue::ConnectBoards(value)
                    | store::CellValue::Dependency(value) => value
                        .links
                        .iter()
                        .map(|link| link.board_id)
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                }
            }))
            .collect();
    target_ids.sort_unstable();
    target_ids.dedup();
    let visible = access::visible_connection_boards(tx, actor_id, &target_ids)?;
    let is_visible = |id: Uuid| visible.iter().any(|board| board.id == id);
    if limit_to_visible_targets {
        for column in &mut read.columns {
            if let Some(config) = &mut column.connection_config {
                config.board_ids.retain(|id| is_visible(*id));
            }
        }
    }
    for cell in &mut read.cells {
        if let store::CellValue::ConnectBoards(value) | store::CellValue::Dependency(value) =
            &mut cell.value
        {
            if limit_to_visible_targets {
                value
                    .links
                    .retain(|link| link.available && is_visible(link.board_id));
                value.total_count = value.links.len() as u64;
                value.has_more = false;
            }
            for link in &mut value.links {
                if !is_visible(link.board_id) {
                    link.available = false;
                    link.item_name = "Unavailable item".into();
                }
            }
        }
    }
    let presentation = store::read_user_presentation(tx, actor_id).map_err(error)?;
    let calendar = crate::visual_context(tx, actor_id)?;
    let audit = AuditPresentation::load(tx, actor_id, &read.cells)?;
    Ok(ColumnTable {
        actor_id,
        user_presentation: UserPresentation::new(
            presentation.revision,
            match presentation.date_format {
                store::UserDateFormat::DayFirst => UserDateFormat::DayFirst,
                store::UserDateFormat::MonthFirst => UserDateFormat::MonthFirst,
            },
            match presentation.time_format {
                store::UserTimeFormat::TwelveHour => UserTimeFormat::TwelveHour,
                store::UserTimeFormat::TwentyFourHour => UserTimeFormat::TwentyFourHour,
            },
        )
        .with_calendar_today(calendar.today)
        .with_calendar_week_start(match calendar.week_start {
            boardcraft_board::views::UserWeekStart::Monday => UserWeekStart::Monday,
            boardcraft_board::views::UserWeekStart::Sunday => UserWeekStart::Sunday,
        }),
        board_revision: read.board_revision,
        can_manage,
        columns: read
            .columns
            .into_iter()
            .map(|column| BoardColumn {
                legacy_field: column.legacy_field,
                is_imported_connection: column.is_imported_connection,
                id: column.id,
                title: column.title,
                kind: from_kind(column.kind),
                position: column.position,
                width: column.width,
                revision: column.revision,
                connected_boards: column.connection_config.as_ref().map_or_else(
                    Vec::new,
                    |config| {
                        visible
                            .iter()
                            .filter(|board| config.board_ids.contains(&board.id))
                            .cloned()
                            .collect()
                    },
                ),
                connection_config: column.connection_config.map(|config| {
                    boardcraft_mobile_edit_client::ConnectionConfig::new(
                        config.board_ids,
                        config.allow_multiple,
                    )
                }),
                button: column
                    .button
                    .map(|button| ButtonColumnSettings::new(button.text, button.color)),
                auto_number: column.auto_number.map(auto_number_settings),
                progress_tracking: column.progress_tracking.map(from_progress_tracking),
                status_completion: from_status_completion(column.status_completion),
                formula: column.formula.map(from_formula_settings),
                mirror: column.mirror.map(from_mirror_settings),
                extraction: column.extraction.map(from_extraction_settings),
                labels: column
                    .labels
                    .into_iter()
                    .map(|label| {
                        DropdownOption::new(
                            label.id,
                            label.name,
                            label.color,
                            label.position,
                            label.archived,
                        )
                    })
                    .collect(),
            })
            .collect(),
        cells: read
            .cells
            .into_iter()
            .map(|cell| cell_with_actor(cell, actor_id, &audit))
            .collect(),
        hidden_columns: read
            .hidden_columns
            .into_iter()
            .map(|column| BoardColumn {
                legacy_field: column.legacy_field,
                is_imported_connection: column.is_imported_connection,
                id: column.id,
                title: column.title,
                kind: from_kind(column.kind),
                position: column.position,
                width: column.width,
                revision: column.revision,
                connected_boards: column.connection_config.as_ref().map_or_else(
                    Vec::new,
                    |config| {
                        visible
                            .iter()
                            .filter(|board| config.board_ids.contains(&board.id))
                            .cloned()
                            .collect()
                    },
                ),
                connection_config: column.connection_config.map(|config| {
                    boardcraft_mobile_edit_client::ConnectionConfig::new(
                        config.board_ids,
                        config.allow_multiple,
                    )
                }),
                button: column
                    .button
                    .map(|button| ButtonColumnSettings::new(button.text, button.color)),
                auto_number: column.auto_number.map(auto_number_settings),
                progress_tracking: column.progress_tracking.map(from_progress_tracking),
                status_completion: from_status_completion(column.status_completion),
                formula: column.formula.map(from_formula_settings),
                mirror: column.mirror.map(from_mirror_settings),
                extraction: column.extraction.map(from_extraction_settings),
                labels: column
                    .labels
                    .into_iter()
                    .map(|label| {
                        DropdownOption::new(
                            label.id,
                            label.name,
                            label.color,
                            label.position,
                            label.archived,
                        )
                    })
                    .collect(),
            })
            .collect(),
    })
}
fn read_mirror_choices(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    actor_id: Uuid,
    connection: Uuid,
) -> Result<Vec<MirrorBoardChoice>, ApiError> {
    let configured = store::read_mirror_connection_boards(tx, board, connection).map_err(error)?;
    let visible = access::visible_mirror_boards(tx, actor_id, &configured)?;
    let visible_ids: Vec<_> = visible.iter().map(|board| board.id).collect();
    let mut by_board: HashMap<_, _> = visible
        .into_iter()
        .map(|board| {
            (
                board.id,
                MirrorBoardChoice {
                    id: board.id,
                    name: board.name,
                    columns: Vec::new(),
                },
            )
        })
        .collect();
    for (board, column) in store::read_mirror_column_choices(tx, &visible_ids).map_err(error)? {
        if let Some(choice) = by_board.get_mut(&board) {
            choice.columns.push(MirrorColumnChoice {
                id: column.id,
                name: column.name,
                kind: from_kind(column.kind),
            });
        }
    }
    Ok(configured
        .into_iter()
        .filter_map(|board| by_board.remove(&board))
        .collect())
}

fn validate_mirror_visibility(
    tx: &mut postgres::Transaction<'_>,
    actor_id: Uuid,
    kind: ColumnKind,
    mirror: &MirrorSettings,
) -> Result<(), ApiError> {
    let board_ids: Vec<_> = mirror
        .targets
        .iter()
        .map(|target| target.board_id)
        .collect();
    if kind != ColumnKind::Mirror
        || board_ids.is_empty()
        || board_ids.len() > 50
        || access::visible_mirror_boards(tx, actor_id, &board_ids)?.len() != board_ids.len()
    {
        return Err(ApiError::MirrorInvalid(
            "Choose a Connect boards column and one accessible Text, Number, Date or Status column of the same type on each selected board.".into(),
        ));
    }
    Ok(())
}

fn to_mirror_settings(settings: MirrorSettings) -> store::MirrorSettings {
    store::MirrorSettings {
        connection_column_id: settings.connection_column_id,
        targets: settings
            .targets
            .into_iter()
            .map(|target| store::MirrorTarget {
                board_id: target.board_id,
                column_id: target.column_id,
            })
            .collect(),
        numbers: match settings.numbers {
            MirrorNumbers::Sum => store::MirrorNumbers::Sum,
            MirrorNumbers::Average => store::MirrorNumbers::Average,
            MirrorNumbers::Minimum => store::MirrorNumbers::Minimum,
            MirrorNumbers::Maximum => store::MirrorNumbers::Maximum,
        },
        done_only: settings.done_only,
    }
}

fn from_mirror_settings(settings: store::MirrorSettings) -> MirrorSettings {
    MirrorSettings {
        connection_column_id: settings.connection_column_id,
        targets: settings
            .targets
            .into_iter()
            .map(|target| MirrorTarget {
                board_id: target.board_id,
                column_id: target.column_id,
            })
            .collect(),
        numbers: match settings.numbers {
            store::MirrorNumbers::Sum => MirrorNumbers::Sum,
            store::MirrorNumbers::Average => MirrorNumbers::Average,
            store::MirrorNumbers::Minimum => MirrorNumbers::Minimum,
            store::MirrorNumbers::Maximum => MirrorNumbers::Maximum,
        },
        done_only: settings.done_only,
    }
}

fn to_extraction_settings(settings: ExtractionSettings) -> store::ExtractionSettings {
    store::ExtractionSettings {
        source_column_id: settings.source_column_id,
        mode: match settings.mode {
            ExtractionMode::NamedField => store::ExtractionMode::NamedField,
            ExtractionMode::Email => store::ExtractionMode::Email,
            ExtractionMode::Phone => store::ExtractionMode::Phone,
            ExtractionMode::Url => store::ExtractionMode::Url,
            ExtractionMode::Number => store::ExtractionMode::Number,
            ExtractionMode::Date => store::ExtractionMode::Date,
            ExtractionMode::Ai => store::ExtractionMode::Ai,
        },
        instructions: settings.instructions,
    }
}

fn from_extraction_settings(settings: store::ExtractionSettings) -> ExtractionSettings {
    ExtractionSettings {
        source_column_id: settings.source_column_id,
        mode: match settings.mode {
            store::ExtractionMode::NamedField => ExtractionMode::NamedField,
            store::ExtractionMode::Email => ExtractionMode::Email,
            store::ExtractionMode::Phone => ExtractionMode::Phone,
            store::ExtractionMode::Url => ExtractionMode::Url,
            store::ExtractionMode::Number => ExtractionMode::Number,
            store::ExtractionMode::Date => ExtractionMode::Date,
            store::ExtractionMode::Ai => ExtractionMode::Ai,
        },
        instructions: settings.instructions,
    }
}

fn to_formula_settings(settings: FormulaSettings) -> store::FormulaSettings {
    store::FormulaSettings {
        expression: settings.expression,
        scope: match settings.scope {
            FormulaScope::AllItems => store::FormulaScope::AllItems,
            FormulaScope::ParentItems => store::FormulaScope::ParentItems,
            FormulaScope::Subitems => store::FormulaScope::Subitems,
        },
    }
}

fn from_formula_settings(settings: store::FormulaSettings) -> FormulaSettings {
    FormulaSettings {
        expression: settings.expression,
        scope: match settings.scope {
            store::FormulaScope::AllItems => FormulaScope::AllItems,
            store::FormulaScope::ParentItems => FormulaScope::ParentItems,
            store::FormulaScope::Subitems => FormulaScope::Subitems,
        },
    }
}

fn from_status_completion(labels: Vec<store::StatusCompletionLabel>) -> Vec<StatusCompletionLabel> {
    labels
        .into_iter()
        .map(|label| StatusCompletionLabel {
            key: label.key,
            label: label.label,
            is_done: label.is_done,
            state: label.state,
        })
        .collect()
}

fn auto_number_settings(settings: store::AutoNumberSettings) -> AutoNumberSettings {
    AutoNumberSettings {
        across_board: settings.across_board,
        descending: settings.descending,
        prefix: settings.prefix,
    }
}

fn to_progress_tracking(
    settings: ProgressTrackingSettings,
) -> Result<store::ProgressTrackingSettings, ApiError> {
    let sources = settings
        .sources
        .into_iter()
        .map(|source| {
            Ok::<_, u16>(store::ProgressWeight {
                column_id: Uuid::parse_str(&source.column_id).map_err(|_| 422u16)?,
                basis_points: source.basis_points,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(store::ProgressTrackingSettings { sources })
}

fn from_progress_tracking(settings: store::ProgressTrackingSettings) -> ProgressTrackingSettings {
    ProgressTrackingSettings {
        sources: settings
            .sources
            .into_iter()
            .map(|source| ProgressWeight {
                column_id: source.column_id.to_string(),
                basis_points: source.basis_points,
            })
            .collect(),
    }
}

#[derive(Default)]
struct AuditPresentation {
    names: HashMap<Uuid, String>,
    timestamps: HashMap<String, (String, String)>,
}

fn account_names(
    tx: &mut postgres::Transaction<'_>,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, String>, ApiError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(tx
        .query("SELECT id,username FROM accounts WHERE id=ANY($1)", &[&ids])
        .map_err(|_| 503u16)?
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect())
}

impl AuditPresentation {
    fn load(
        tx: &mut postgres::Transaction<'_>,
        viewer: Uuid,
        cells: &[store::TypedCell],
    ) -> Result<Self, ApiError> {
        let mut actor_ids = HashSet::new();
        let mut stamps = HashSet::new();
        for cell in cells {
            if let store::CellValue::CreationLog(stamp) | store::CellValue::LastUpdated(stamp) =
                &cell.value
            {
                actor_ids.extend(stamp.actor_id);
                if !stamp.at.is_empty() {
                    stamps.insert(stamp.at.as_str());
                }
            }
        }
        if stamps.is_empty() && actor_ids.is_empty() {
            return Ok(Self::default());
        }
        let actor_ids: Vec<_> = actor_ids.into_iter().collect();
        let names = account_names(tx, &actor_ids)?;
        let stamps: Vec<_> = stamps.into_iter().collect();
        let timestamps = tx.query(
            "WITH viewer_zone AS (
                 SELECT COALESCE((SELECT zone.name FROM personal_profiles profile
                                JOIN pg_timezone_names zone ON zone.name=profile.time_zone
                                WHERE profile.account_id=$2), 'Australia/Brisbane') AS name
             )
             SELECT stamp,to_char(local_stamp,'YYYY-MM-DD'),to_char(local_stamp,'HH24:MI')
             FROM unnest($1::text[]) AS stamps(stamp)
             CROSS JOIN viewer_zone
             CROSS JOIN LATERAL (SELECT stamp::timestamptz AT TIME ZONE viewer_zone.name AS local_stamp) localized",
            &[&stamps, &viewer],
        )
        .map_err(|_| 503u16)?
        .into_iter()
        .map(|row| (row.get(0), (row.get(1), row.get(2))))
        .collect();
        Ok(Self { names, timestamps })
    }

    fn stamp(&self, stamp: store::ItemAuditStamp) -> ItemAuditStamp {
        let actor_name = stamp
            .actor_id
            .and_then(|id| self.names.get(&id).cloned())
            .or_else(|| stamp.actor_name.filter(|name| !name.trim().is_empty()))
            .unwrap_or_else(|| "Unknown source person".into());
        let (local_date, local_time) = self.timestamps.get(&stamp.at).cloned().unwrap_or_default();
        ItemAuditStamp {
            actor_id: stamp.actor_id,
            actor_name,
            at: stamp.at,
            local_date,
            local_time,
        }
    }
}

fn cell_with_actor(cell: store::TypedCell, actor: Uuid, audit: &AuditPresentation) -> TypedCell {
    TypedCell {
        column_id: cell.column_id,
        item_id: cell.item_id,
        revision: cell.revision,
        value: from_value(cell.value, actor, audit),
    }
}
fn values(value: &store::CellValue) -> Vec<String> {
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
fn to_kind(kind: ColumnKind) -> store::ColumnKind {
    match kind {
        ColumnKind::ConnectBoards => store::ColumnKind::ConnectBoards,
        ColumnKind::Dependency => store::ColumnKind::Dependency,
        ColumnKind::Files => store::ColumnKind::Files,
        ColumnKind::Text => store::ColumnKind::Text,
        ColumnKind::LongText => store::ColumnKind::LongText,
        ColumnKind::Status => store::ColumnKind::Status,
        ColumnKind::Number => store::ColumnKind::Number,
        ColumnKind::Rating => store::ColumnKind::Rating,
        ColumnKind::ColorPicker => store::ColumnKind::ColorPicker,
        ColumnKind::Checkbox => store::ColumnKind::Checkbox,
        ColumnKind::Date => store::ColumnKind::Date,
        ColumnKind::Link => store::ColumnKind::Link,
        ColumnKind::Email => store::ColumnKind::Email,
        ColumnKind::Phone => store::ColumnKind::Phone,
        ColumnKind::Hour => store::ColumnKind::Hour,
        ColumnKind::Country => store::ColumnKind::Country,
        ColumnKind::Week => store::ColumnKind::Week,
        ColumnKind::Location => store::ColumnKind::Location,
        ColumnKind::Timeline => store::ColumnKind::Timeline,
        ColumnKind::WorldClock => store::ColumnKind::WorldClock,
        ColumnKind::Doc => store::ColumnKind::Doc,
        ColumnKind::Vote => store::ColumnKind::Vote,
        ColumnKind::ItemId => store::ColumnKind::ItemId,
        ColumnKind::CreationLog => store::ColumnKind::CreationLog,
        ColumnKind::LastUpdated => store::ColumnKind::LastUpdated,
        ColumnKind::AutoNumber => store::ColumnKind::AutoNumber,
        ColumnKind::ProgressTracking => store::ColumnKind::ProgressTracking,
        ColumnKind::Formula => store::ColumnKind::Formula,
        ColumnKind::Mirror => store::ColumnKind::Mirror,
        ColumnKind::TimeTracking => store::ColumnKind::TimeTracking,
        ColumnKind::ExtractInfo => store::ColumnKind::ExtractInfo,
        ColumnKind::Button => store::ColumnKind::Button,
        ColumnKind::People => store::ColumnKind::People,
        ColumnKind::Dropdown => store::ColumnKind::Dropdown,
        ColumnKind::Tags => store::ColumnKind::Tags,
    }
}
fn from_kind(kind: store::ColumnKind) -> ColumnKind {
    match kind {
        store::ColumnKind::ConnectBoards => ColumnKind::ConnectBoards,
        store::ColumnKind::Dependency => ColumnKind::Dependency,
        store::ColumnKind::Files => ColumnKind::Files,
        store::ColumnKind::Text => ColumnKind::Text,
        store::ColumnKind::LongText => ColumnKind::LongText,
        store::ColumnKind::Status => ColumnKind::Status,
        store::ColumnKind::Number => ColumnKind::Number,
        store::ColumnKind::Rating => ColumnKind::Rating,
        store::ColumnKind::ColorPicker => ColumnKind::ColorPicker,
        store::ColumnKind::Checkbox => ColumnKind::Checkbox,
        store::ColumnKind::Date => ColumnKind::Date,
        store::ColumnKind::Link => ColumnKind::Link,
        store::ColumnKind::Email => ColumnKind::Email,
        store::ColumnKind::Phone => ColumnKind::Phone,
        store::ColumnKind::Hour => ColumnKind::Hour,
        store::ColumnKind::Country => ColumnKind::Country,
        store::ColumnKind::Week => ColumnKind::Week,
        store::ColumnKind::Location => ColumnKind::Location,
        store::ColumnKind::Timeline => ColumnKind::Timeline,
        store::ColumnKind::WorldClock => ColumnKind::WorldClock,
        store::ColumnKind::Doc => ColumnKind::Doc,
        store::ColumnKind::Vote => ColumnKind::Vote,
        store::ColumnKind::ItemId => ColumnKind::ItemId,
        store::ColumnKind::CreationLog => ColumnKind::CreationLog,
        store::ColumnKind::LastUpdated => ColumnKind::LastUpdated,
        store::ColumnKind::AutoNumber => ColumnKind::AutoNumber,
        store::ColumnKind::ProgressTracking => ColumnKind::ProgressTracking,
        store::ColumnKind::Formula => ColumnKind::Formula,
        store::ColumnKind::Mirror => ColumnKind::Mirror,
        store::ColumnKind::TimeTracking => ColumnKind::TimeTracking,
        store::ColumnKind::ExtractInfo => ColumnKind::ExtractInfo,
        store::ColumnKind::Button => ColumnKind::Button,
        store::ColumnKind::People => ColumnKind::People,
        store::ColumnKind::Dropdown => ColumnKind::Dropdown,
        store::ColumnKind::Tags => ColumnKind::Tags,
    }
}
/// Approval is an Admin-only legacy property, independent of the displayed title.
pub(super) fn authorize_value(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    column: Uuid,
    item: ItemId,
    role: boardcraft_account::Role,
    value: store::CellValue,
) -> Result<store::CellValue, ApiError> {
    if let store::CellValue::People(Some(people)) = &value {
        // The board store checks team membership identities and duplicates.
        // Lock newly assigned local accounts through commit. Retained people
        // can stay on this cell after losing eligibility or being removed.
        if people.people().len() > 10_000 {
            return Err(ApiError::PeopleVoters);
        }
        let ids = people
            .people()
            .iter()
            .filter(|id| !id.starts_with("team:"))
            .map(|id| Uuid::parse_str(id).map_err(|_| ApiError::PeopleVoters))
            .collect::<Result<Vec<_>, _>>()?;
        if !ids.is_empty() {
            let allowed = tx.query(
                "SELECT id FROM accounts WHERE id=ANY($1) AND active AND role IN ('owner','member')
                 ORDER BY id FOR SHARE",
                &[&ids],
            ).map_err(|_| ApiError::Status(503))?;
            if allowed.len() != ids.len() {
                let mut eligible = allowed
                    .into_iter()
                    .map(|row| row.get::<_, Uuid>(0))
                    .collect::<std::collections::HashSet<_>>();
                if let Some(row) = tx.query_opt(
                    "SELECT people FROM item_cells WHERE board_id=$1 AND column_id=$2 AND item_id=$3 FOR UPDATE",
                    &[&board.as_uuid(), &column, &item.as_uuid()],
                ).map_err(|_| ApiError::Status(503))? {
                    let prior = row.get::<_, Option<Vec<String>>>(0).unwrap_or_default();
                    eligible.extend(prior.iter().filter_map(|s| Uuid::parse_str(s).ok()));
                }
                if ids.iter().any(|id| !eligible.contains(id)) {
                    return Err(ApiError::PeopleVoters);
                }
            }
        }
    }
    let store::CellValue::Checkbox(checked) = value else {
        return Ok(value);
    };
    let approval = tx.query_opt(
        "SELECT 1 FROM board_columns WHERE board_id=$1 AND id=$2 AND legacy_field='approved' AND state=0 FOR SHARE",
        &[&board.as_uuid(), &column],
    ).map_err(|_| ApiError::Status(503))?.is_some();
    if !approval {
        return Ok(value);
    }
    if role != boardcraft_account::Role::Owner {
        return Err(ApiError::Status(403));
    }
    Ok(store::CellValue::Checkbox(Some(checked.unwrap_or(false))))
}

pub(super) fn to_value(value: CellValue) -> Result<store::CellValue, ApiError> {
    Ok(match value {
        CellValue::ConnectBoards(value) => store::CellValue::ConnectBoards(
            store::ConnectionCell::new(
                value.item_revision,
                value.column_revision,
                value
                    .links
                    .into_iter()
                    .map(|link| {
                        store::ConnectionLink::new(
                            link.item_id,
                            link.board_id,
                            link.item_name,
                            link.available,
                        )
                    })
                    .collect(),
                value.total_count,
                value.has_more,
            )
            .with_original_text(value.original_text),
        ),
        CellValue::Files(count) => store::CellValue::Files(count),
        CellValue::Text(value) => store::CellValue::Text(value),
        CellValue::ExtractInfo(value) => store::CellValue::ExtractInfo(value),
        CellValue::LongText(value) => store::CellValue::LongText(value),
        CellValue::Hour(value) => store::CellValue::Hour(value),
        CellValue::Status(value) => store::CellValue::Status(value),
        CellValue::Number(value) => store::CellValue::Number(value),
        CellValue::Rating(value) => store::CellValue::Rating(value),
        CellValue::ColorPicker(value) => store::CellValue::ColorPicker(value),
        CellValue::Checkbox(value) => store::CellValue::Checkbox(value),
        CellValue::Date(value) => {
            store::CellValue::Date(value.map(|value| store::DateValue::new(value.date, value.time)))
        }
        CellValue::Link(value) => store::CellValue::Link(value.map(|value| {
            store::LinkValue::new(value.url().to_owned(), value.label().map(str::to_owned))
        })),
        CellValue::Email(value) => store::CellValue::Email(value.map(|value| {
            store::EmailValue::new(value.address().to_owned(), value.label().map(str::to_owned))
        })),
        CellValue::Phone(value) => store::CellValue::Phone(value.map(|value| {
            store::PhoneValue::new(
                value.number().to_owned(),
                value.country().map(str::to_owned),
            )
        })),
        CellValue::Week(value) => store::CellValue::Week(value),
        CellValue::Country(value) => store::CellValue::Country(value.map(|value| {
            store::CountryValue::new(value.code().to_owned(), value.name().to_owned())
        })),
        CellValue::Location(value) => store::CellValue::Location(value.map(|value| {
            store::LocationValue::new(
                value.address().to_owned(),
                value.latitude().to_owned(),
                value.longitude().to_owned(),
            )
        })),
        CellValue::Timeline(value) => store::CellValue::Timeline(value.map(|value| {
            store::TimelineValue::new(value.start().to_owned(), value.end().to_owned())
        })),
        CellValue::WorldClock(value) => store::CellValue::WorldClock(value),
        CellValue::Doc(value) => {
            store::CellValue::Doc(value.map(|value| {
                store::DocValue::new(value.title().to_owned(), value.html().to_owned())
            }))
        }
        CellValue::Vote(value) => store::CellValue::Vote(
            value.map(|value| store::VoteValue::new(value.voters().to_vec())),
        ),
        CellValue::ItemId(value) => store::CellValue::ItemId(value),
        CellValue::CreationLog(_)
        | CellValue::LastUpdated(_)
        | CellValue::ProgressTracking(_)
        | CellValue::Formula(_)
        | CellValue::Mirror(_)
        | CellValue::TimeTracking(_)
        | CellValue::Dependency(_) => {
            return Err(422.into());
        }
        CellValue::AutoNumber(value) => store::CellValue::AutoNumber(value),
        CellValue::Button(value) => store::CellValue::Button(value),
        CellValue::People(value) => store::CellValue::People(
            value.map(|value| store::PeopleValue::new(value.people().to_vec())),
        ),
        CellValue::Dropdown(value) => store::CellValue::Dropdown(
            value.map(|value| store::DropdownValue::new(value.label_ids().to_vec())),
        ),
        CellValue::Tags(value) => {
            store::CellValue::Tags(value.map(|value| store::TagsValue::new(value.tags().to_vec())))
        }
    })
}
fn from_connection(value: store::ConnectionCell) -> boardcraft_mobile_edit_client::ConnectionCell {
    boardcraft_mobile_edit_client::ConnectionCell::new(
        value.item_revision,
        value.column_revision,
        value
            .links
            .into_iter()
            .map(|link| {
                boardcraft_mobile_edit_client::ConnectionLink::new(
                    link.item_id,
                    link.board_id,
                    link.item_name,
                    link.available,
                )
            })
            .collect(),
        value.total_count,
        value.has_more,
    )
    .with_original_text(value.original_text)
}

fn from_value(value: store::CellValue, actor: Uuid, audit: &AuditPresentation) -> CellValue {
    match value {
        store::CellValue::ConnectBoards(value) => CellValue::ConnectBoards(from_connection(value)),
        store::CellValue::Dependency(value) => CellValue::Dependency(from_connection(value)),
        store::CellValue::Files(count) => CellValue::Files(count),
        store::CellValue::Text(value) => CellValue::Text(value),
        store::CellValue::ExtractInfo(value) => CellValue::ExtractInfo(value),
        store::CellValue::LongText(value) => CellValue::LongText(value),
        store::CellValue::Hour(value) => CellValue::Hour(value),
        store::CellValue::Status(value) => CellValue::Status(value),
        store::CellValue::Number(value) => CellValue::Number(value),
        store::CellValue::Rating(value) => CellValue::Rating(value),
        store::CellValue::ColorPicker(value) => CellValue::ColorPicker(value),
        store::CellValue::Checkbox(value) => CellValue::Checkbox(value),
        store::CellValue::Date(value) => {
            CellValue::Date(value.map(|value| DateValue::new(value.date, value.time)))
        }
        store::CellValue::Link(value) => {
            CellValue::Link(value.map(|value| {
                LinkValue::new(value.url().to_owned(), value.label().map(str::to_owned))
            }))
        }
        store::CellValue::Email(value) => CellValue::Email(value.map(|value| {
            EmailValue::new(value.address().to_owned(), value.label().map(str::to_owned))
        })),
        store::CellValue::Phone(value) => CellValue::Phone(value.map(|value| {
            PhoneValue::new(
                value.number().to_owned(),
                value.country().map(str::to_owned),
            )
        })),
        store::CellValue::Week(value) => CellValue::Week(value),
        store::CellValue::Country(value) => CellValue::Country(
            value.map(|value| CountryValue::new(value.code().to_owned(), value.name().to_owned())),
        ),
        store::CellValue::Location(value) => CellValue::Location(value.map(|value| {
            LocationValue::new(
                value.address().to_owned(),
                value.latitude().to_owned(),
                value.longitude().to_owned(),
            )
        })),
        store::CellValue::Timeline(value) => CellValue::Timeline(
            value.map(|value| TimelineValue::new(value.start().to_owned(), value.end().to_owned())),
        ),
        store::CellValue::WorldClock(value) => CellValue::WorldClock(value),
        store::CellValue::Doc(value) => CellValue::Doc(
            value.map(|value| DocValue::new(value.title().to_owned(), value.html().to_owned())),
        ),
        store::CellValue::Vote(value) => CellValue::Vote(value.map(|value| {
            let checked = value
                .voters()
                .iter()
                .any(|voter| voter == &actor.to_string());
            VoteValue::new(value.voters().to_vec(), checked)
        })),
        store::CellValue::ItemId(value) => CellValue::ItemId(value),
        store::CellValue::CreationLog(value) => CellValue::CreationLog(audit.stamp(value)),
        store::CellValue::LastUpdated(value) => CellValue::LastUpdated(audit.stamp(value)),
        store::CellValue::AutoNumber(value) => CellValue::AutoNumber(value),
        store::CellValue::ProgressTracking(value) => CellValue::ProgressTracking(value),
        store::CellValue::Formula(value) => CellValue::Formula(FormulaValue {
            number_text: value.number_text,
            error: value.error,
            applicable: value.applicable,
        }),
        store::CellValue::Mirror(value) => CellValue::Mirror(MirrorValue {
            kind: value.kind.map(from_kind),
            values: value
                .values
                .into_iter()
                .map(|value| MirroredValue {
                    item_id: value.item_id,
                    board_id: value.board_id,
                    item_name: value.item_name,
                    column_id: value.column_id,
                    text: value.text,
                    color: value.color,
                    done: value.done,
                })
                .collect(),
            number_result: value.number_result,
            done_only: value.done_only,
            issue: value.issue,
        }),
        store::CellValue::TimeTracking(value) => CellValue::TimeTracking(TimeTrackingValue {
            completed_seconds: value.completed_seconds,
            running_since: value.running_since,
            running_id: value.running_id,
        }),
        store::CellValue::Button(value) => CellValue::Button(value),
        store::CellValue::People(value) => {
            CellValue::People(value.map(|value| PeopleValue::new(value.people().to_vec())))
        }
        store::CellValue::Dropdown(value) => {
            CellValue::Dropdown(value.map(|value| DropdownValue::new(value.label_ids().to_vec())))
        }
        store::CellValue::Tags(value) => {
            CellValue::Tags(value.map(|value| TagsValue::new(value.tags().to_vec())))
        }
    }
}
pub(super) fn error(error: store::ColumnError) -> ApiError {
    match error {
        store::ColumnError::Missing => ApiError::Status(404),
        store::ColumnError::Invalid => ApiError::Status(422),
        store::ColumnError::Formula(message) => ApiError::FormulaInvalid(message),
        store::ColumnError::Mirror(message) => ApiError::MirrorInvalid(message),
        store::ColumnError::Extraction(message) => ApiError::ExtractionInvalid(message),
        store::ColumnError::ConnectionTextConfirmation => ApiError::ConnectionTextConfirmation,
        store::ColumnError::DependencyExists => ApiError::DependencyExists,
        store::ColumnError::NumberFormat => ApiError::NumberFormat,
        store::ColumnError::NumberInexact => ApiError::NumberInexact,
        store::ColumnError::DateClock => ApiError::DateClock,
        store::ColumnError::DateRange => ApiError::DateRange,
        store::ColumnError::RatingRange => ApiError::Status(422),
        store::ColumnError::ColorHex => ApiError::Status(422),
        store::ColumnError::LinkFormat => ApiError::LinkFormat,
        store::ColumnError::EmailFormat => ApiError::EmailFormat,
        store::ColumnError::PhoneFormat => ApiError::PhoneFormat,
        store::ColumnError::PhoneCountry => ApiError::PhoneCountry,
        store::ColumnError::HourFormat => ApiError::HourFormat,
        store::ColumnError::CountryFormat => ApiError::CountryFormat,
        store::ColumnError::WeekStart => ApiError::WeekStart,
        store::ColumnError::LocationFormat => ApiError::LocationFormat,
        store::ColumnError::LocationCoordinate => ApiError::LocationCoordinate,
        store::ColumnError::TimelineRange => ApiError::TimelineRange,
        store::ColumnError::WorldClockZone => ApiError::WorldClockZone,
        store::ColumnError::DocFormat => ApiError::DocFormat,
        store::ColumnError::VoteVoters => ApiError::VoteVoters,
        store::ColumnError::PeopleVoters => ApiError::PeopleVoters,
        store::ColumnError::DropdownOptions => ApiError::DropdownOptions,
        store::ColumnError::TagsFormat => ApiError::TagsFormat,
        store::ColumnError::TextLimit => ApiError::TextLimit,
        store::ColumnError::HistoryEncoding => ApiError::Status(500),
        store::ColumnError::Conflict => ApiError::Status(409),
        store::ColumnError::Database(error) => {
            log::error!("column storage sqlstate={:?}", error.code());
            ApiError::Status(503)
        }
    }
}
