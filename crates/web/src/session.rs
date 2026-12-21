//! Same-origin transport; the host alone holds the account bearer.
use boardcraft_client::{
    ArchiveRead, AutomationCatalog, AutomationHistory, AutomationRule, ButtonOutcome, CellEdit,
    ChartReport, ColumnSaveError, ColumnTable, CreateColumn, CreateKanbanItem, EditError,
    FileEntry, FilePage, GroupSelection, MAXIMUM_STORED_FILE_BYTES, MainTableGroup, MainTableRead,
    MapQuery, MapReport, NameEdit, RangeSelection, RecoveryRequest, RemoveColumnFile,
    ReorderColumns, SaveAutomationRule, SaveDropdownOptions, SaveMapView, SaveVisualView,
    SavedItem, SavedView, SetColumnState, StatusCell, StatusEdit, StatusTable, TableCommand,
    TableWindow, TypedCell, UploadColumnFile, UploadItemFile, ViewFacets, ViewFacetsQuery,
    ViewFilters, ViewPrincipal, VisualQuery, VisualReport,
};
use boardcraft_client::{
    ChangeDecoder, ChangeEvent, ChangeTimeSession, ConnectionBoardPage, ConnectionCell,
    ConnectionItemPage, ConnectionPreview, MirrorBoardChoice, SaveBoardConnections,
    TimeSessionOutcome, TrackedHistory,
};
use boardcraft_client::{
    DeleteView, DuplicateView, ReorderViews, SaveBoardView, TableStructure, TableViewQuery,
    ViewCatalog,
};
use boardcraft_client::{
    ExtractionAvailability, ExtractionError, ExtractionRequest, ExtractionResult,
    SaveExtractedValue,
};
use boardcraft_client::{
    ItemImportConfig, ItemImportError, ItemImportRecord, MAXIMUM_ITEM_IMPORT_RESPONSE,
    item_import_upload_path,
};
use boardcraft_client::{
    MAXIMUM_SELECTION_EXPORT_BYTES, SELECTION_EXPORT_CONTENT_TYPE, SelectionExportError,
};
use futures::{FutureExt, future::Either};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

pub(super) async fn monday_account_details(
    binding: &str,
    run_id: String,
    team: bool,
    search: String,
    offset: i32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::AccountImportDetails, ItemImportError> {
    let spec =
        boardcraft_client::ops::item_import::monday_account_details(run_id, team, search, offset)?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}
pub(super) async fn monday_account_file(
    binding: &str,
    run_id: String,
    path: String,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::monday_account_file(run_id, path)?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}
pub(super) async fn monday_account_catalog(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::AccountImportCatalog, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::monday_account_catalog()?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}
pub(super) async fn upload_monday_account_chunk(
    binding: &str,
    upload_id: Uuid,
    file_name: String,
    offset: u64,
    total: u64,
    bytes: Vec<u8>,
    cancel: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::upload_monday_account_chunk(
        upload_id, file_name, offset, total, bytes, cancel,
    )?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}

pub(super) async fn monday_account_progress(
    binding: &str,
    cancel: bool,
    paused: Option<bool>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::monday_account_progress(cancel, paused)?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}

pub(super) async fn import_monday_account(
    binding: &str,
    file_name: &str,
    subdomain: &str,
    skip_existing: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::import_monday_account(
        file_name,
        subdomain,
        skip_existing,
    )?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}

pub(super) async fn upload_item_import(
    binding: &str,
    board: Uuid,
    id: Uuid,
    name: &str,
    bytes: &[u8],
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ItemImportRecord, ItemImportError> {
    let path = item_import_upload_path(board, id, name, bytes.len())?;
    let reply = binary_request_with_decoder(
        binding,
        "POST",
        &path,
        Some(("application/octet-stream", bytes)),
        ("application/json", MAXIMUM_ITEM_IMPORT_RESPONSE),
        executor,
        ItemImportError::from_http,
    )
    .await?;
    let record: ItemImportRecord =
        serde_json::from_slice(&reply).map_err(|_| EditError::Transport)?;
    boardcraft_client::ops::item_import::checked(record, id)
}

pub(super) async fn read_item_import(
    binding: &str,
    board: Uuid,
    id: Uuid,
    header_row: u32,
    sheet: Option<&str>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ItemImportRecord, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::read_item_import(board, id, header_row, sheet)?;
    let (record, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await?;
    boardcraft_client::ops::item_import::checked(record, id)
}

pub(super) async fn recent_item_imports(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<ItemImportRecord>, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::recent_item_imports(board)?;
    request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}

pub(super) async fn validate_item_import(
    binding: &str,
    board: Uuid,
    id: Uuid,
    revision: i64,
    config: &ItemImportConfig,
    new_board_name: Option<&str>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ItemImportRecord, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::validate_item_import(
        board,
        id,
        revision,
        config,
        new_board_name,
    )?;
    let (record, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await?;
    boardcraft_client::ops::item_import::checked(record, id)
}

pub(super) async fn apply_item_import(
    binding: &str,
    board: Uuid,
    id: Uuid,
    revision: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ItemImportRecord, ItemImportError> {
    let spec = boardcraft_client::ops::item_import::apply_item_import(board, id, revision)?;
    let (record, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_item_import,
    )
    .await?;
    boardcraft_client::ops::item_import::checked(record, id)
}

pub(super) async fn extraction_availability(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ExtractionAvailability, EditError> {
    request_op_value(
        binding,
        boardcraft_client::ops::columns::extraction_availability()?,
        executor,
    )
    .await
}

pub(super) async fn run_column_extraction(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    input: &ExtractionRequest,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ExtractionResult, ExtractionError> {
    let spec = boardcraft_client::ops::columns::run_column_extraction(board, item, column, input)?;
    let (result, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_extraction::<ExtractionResult>,
    )
    .await?;
    boardcraft_client::ops::columns::checked_extraction(result, input)
}

pub(super) async fn save_extracted_value(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    input: &SaveExtractedValue,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TypedCell, ExtractionError> {
    let spec = boardcraft_client::ops::columns::save_extracted_value(board, item, column, input)?;
    let (cell, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_extraction::<TypedCell>,
    )
    .await?;
    boardcraft_client::ops::columns::checked_extracted_cell(input, item, column, cell)
}

pub(super) async fn time_tracking_history(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TrackedHistory, EditError> {
    let spec = boardcraft_client::ops::columns::time_tracking_history(board, item, column, offset)?;
    let (history, _): (TrackedHistory, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::columns::checked_time_tracking_history(history)
}

pub(super) async fn change_time_session(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    input: &ChangeTimeSession,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TimeSessionOutcome, EditError> {
    let spec = boardcraft_client::ops::columns::change_time_session(board, item, column, input)?;
    let (outcome, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_time_session,
    )
    .await?;
    boardcraft_client::ops::columns::checked_time_session(outcome, item, column)
}

pub(super) async fn mirror_choices(
    binding: &str,
    board: Uuid,
    connection_column: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<MirrorBoardChoice>, EditError> {
    let spec = boardcraft_client::ops::columns::mirror_choices(board, connection_column)?;
    let (choices, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::checked_mirror_choices(choices)
}

pub(super) async fn connection_preview(
    binding: &str,
    board: Uuid,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionPreview, EditError> {
    let spec = boardcraft_client::ops::connections::preview(board, item)?;
    let (preview, _): (ConnectionPreview, _) = request_op(binding, spec, executor).await?;
    preview.checked(board, item)
}

pub(super) async fn connection_boards(
    binding: &str,
    board: Uuid,
    search: &str,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionBoardPage, EditError> {
    let spec = boardcraft_client::ops::connections::boards(board, search, offset)?;
    let (page, _): (ConnectionBoardPage, _) = request_op(binding, spec, executor).await?;
    page.checked()
}
pub(super) async fn connection_items(
    binding: &str,
    board: Uuid,
    column: Uuid,
    target_board: Uuid,
    search: &str,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionItemPage, EditError> {
    let spec =
        boardcraft_client::ops::connections::items(board, column, target_board, search, offset)?;
    let (page, _): (ConnectionItemPage, _) = request_op(binding, spec, executor).await?;
    page.checked(target_board, offset)
}
pub(super) async fn connection_cell(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionCell, EditError> {
    let spec = boardcraft_client::ops::connections::cell(board, column, item)?;
    let (cell, _): (ConnectionCell, _) = request_op(binding, spec, executor).await?;
    cell.checked()
}
pub(super) async fn save_connections(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    input: &SaveBoardConnections,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionCell, EditError> {
    let spec = boardcraft_client::ops::connections::save(board, column, item, input)?;
    let (cell, _): (ConnectionCell, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::connections::checked_saved_cell(cell, input)
}
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestCredentials, RequestInit, RequestMode, RequestRedirect, Response};

#[cfg(target_family = "wasm")]
use boardcraft_client::{BoardCatalog, BoardRecord, Credentials};
#[cfg(target_family = "wasm")]
pub(super) enum Resolution {
    Accepted,
    Rejected,
    Unavailable,
}
struct AbortOnDrop(web_sys::AbortController);
#[derive(Default)]
struct Metadata {
    editable: bool,
    manageable: bool,
    revision: Option<i64>,
    view_revision: Option<i64>,
    search_revision: Option<Uuid>,
}
impl Metadata {
    fn meta(&self) -> boardcraft_client::gql::Meta {
        boardcraft_client::gql::Meta {
            editable: self.editable,
            manageable: self.manageable,
            board_revision: self.revision,
            view_revision: self.view_revision,
            search_revision: self.search_revision,
        }
    }
}
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Read session-scoped accepted changes using the same browser binding as
/// GraphQL. `after` is the last applied sequence, so a reconnect resumes from
/// the host's retained history instead of losing changes.
pub(super) async fn listen_changes(
    binding: &str,
    after: Option<u64>,
    executor: &gpui_kit::BackgroundExecutor,
    mut accept: impl FnMut(ChangeEvent),
) -> Result<(), EditError> {
    let controller = web_sys::AbortController::new().map_err(|_| EditError::Transport)?;
    let _abort = AbortOnDrop(controller.clone());
    let options = RequestInit::new();
    options.set_credentials(RequestCredentials::SameOrigin);
    options.set_mode(RequestMode::SameOrigin);
    options.set_redirect(RequestRedirect::Error);
    options.set_signal(Some(&controller.signal()));
    let request = Request::new_with_str_and_init("/web/api/navigation/events", &options)
        .map_err(|_| EditError::Transport)?;
    request
        .headers()
        .set("Boardcraft-Web", binding)
        .map_err(|_| EditError::Transport)?;
    request
        .headers()
        .set("Accept", "text/event-stream")
        .map_err(|_| EditError::Transport)?;
    if let Some(after) = after {
        request
            .headers()
            .set("Last-Event-ID", &after.to_string())
            .map_err(|_| EditError::Transport)?;
    }
    let window = web_sys::window().ok_or(EditError::Transport)?;
    // A hung connect or a silently stalled stream must become a transport
    // failure so the shell reconnects with Last-Event-ID instead of waiting
    // forever. The host sends a keep-alive every 10 seconds.
    let response: Response = match futures::future::select(
        JsFuture::from(window.fetch_with_request(&request)).boxed_local(),
        executor
            .timer(std::time::Duration::from_secs(12))
            .boxed_local(),
    )
    .await
    {
        Either::Left((response, _)) => response.map_err(|_| EditError::Transport)?,
        Either::Right(_) => return Err(EditError::Transport),
    }
    .dyn_into()
    .map_err(|_| EditError::Transport)?;
    if response.status() == 401 {
        return Err(EditError::SessionRejected);
    }
    if response.status() != 200
        || response
            .headers()
            .get("Content-Type")
            .ok()
            .flatten()
            .as_deref()
            != Some("text/event-stream")
    {
        return Err(EditError::Transport);
    }
    let stream = response.body().ok_or(EditError::Transport)?;
    let reader =
        web_sys::ReadableStreamDefaultReader::new(&stream).map_err(|_| EditError::Transport)?;
    let mut decoder = ChangeDecoder::default();
    loop {
        let result: web_sys::ReadableStreamReadResult = match futures::future::select(
            JsFuture::from(reader.read()).boxed_local(),
            // The host's keep-alive interval is 10 seconds; two missed
            // intervals mean the stream is dead.
            executor
                .timer(std::time::Duration::from_secs(22))
                .boxed_local(),
        )
        .await
        {
            Either::Left((result, _)) => result.map_err(|_| EditError::Transport)?,
            // No event and no keep-alive arrived; the stream is dead.
            Either::Right(_) => return Err(EditError::Transport),
        }
        .unchecked_into();
        if result.get_done() == Some(true) {
            return Err(EditError::Transport);
        }
        let chunk = result
            .get_value()
            .dyn_into::<web_sys::js_sys::Uint8Array>()
            .map_err(|_| EditError::Transport)?;
        decoder.push(&chunk.to_vec(), &mut accept)?;
    }
}

async fn request<T: DeserializeOwned>(
    binding: &str,
    method: &str,
    path: &str,
    body: Option<String>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(T, Metadata), EditError> {
    request_with_decoder(
        binding,
        method,
        path,
        body,
        executor,
        boardcraft_client::gql::decode,
    )
    .await
}

async fn request_with_decoder<T: DeserializeOwned, E: From<EditError>>(
    binding: &str,
    method: &str,
    path: &str,
    body: Option<String>,
    executor: &gpui_kit::BackgroundExecutor,
    decode_result: impl FnOnce(
        &boardcraft_client::gql::Call,
        &serde_json::Value,
    ) -> Result<(T, boardcraft_client::gql::Meta), E>,
) -> Result<(T, Metadata), E> {
    let parsed = match body.as_deref() {
        Some(text) => Some(
            serde_json::from_str::<serde_json::Value>(text).map_err(|_| EditError::InvalidDraft)?,
        ),
        None => None,
    };
    // Session issuance/revocation keep their existing same-origin HTTP shapes;
    // every product operation is GraphQL.
    let plain = matches!(
        path,
        "/session" | "/session/setup" | "/session/logout" | "/session/forgot-password"
    );
    let translated = if plain {
        None
    } else {
        Some(boardcraft_client::gql::translate(
            method,
            path,
            parsed.as_ref(),
        )?)
    };
    let request_method = if translated.is_some() { "POST" } else { method };
    let target = match &translated {
        Some(_) => "/web/api/graphql".to_owned(),
        None => format!("/web/api{path}"),
    };
    let payload = match &translated {
        Some(call) => serde_json::json!({
            "query": call.document,
            "variables": call.variables,
        })
        .to_string(),
        None => body.unwrap_or_default(),
    };
    let controller = web_sys::AbortController::new().map_err(|_| EditError::Transport)?;
    let _abort = AbortOnDrop(controller.clone());
    let connection_error = if translated
        .as_ref()
        .is_some_and(|call| call.field == "visualReport")
    {
        EditError::Network
    } else {
        EditError::Transport
    };
    let timeout_error = std::cell::Cell::new(connection_error);
    let deadline = translated
        .as_ref()
        .and_then(|call| call.search_timeout())
        .unwrap_or(std::time::Duration::from_secs(12));
    let work = async {
        let options = RequestInit::new();
        options.set_method(request_method);
        options.set_credentials(RequestCredentials::SameOrigin);
        options.set_mode(RequestMode::SameOrigin);
        options.set_redirect(RequestRedirect::Error);
        options.set_signal(Some(&controller.signal()));
        if !payload.is_empty() {
            options.set_body(&JsValue::from_str(&payload));
        }
        let request =
            Request::new_with_str_and_init(&target, &options).map_err(|_| EditError::Transport)?;
        request
            .headers()
            .set("Boardcraft-Web", binding)
            .map_err(|_| EditError::Transport)?;
        request
            .headers()
            .set("Content-Type", "application/json")
            .map_err(|_| EditError::Transport)?;
        let window = web_sys::window().ok_or(EditError::Transport)?;
        let response: Response = JsFuture::from(window.fetch_with_request(&request))
            .await
            .map_err(|_| connection_error)?
            .dyn_into()
            .map_err(|_| EditError::Transport)?;
        timeout_error.set(EditError::Transport);
        match response.status() {
            200..=299 => (),
            401 => return Err(EditError::SessionRejected.into()),
            403 => return Err(EditError::PermissionDenied.into()),
            404 => return Err(EditError::Missing.into()),
            409 => return Err(EditError::Conflict.into()),
            422 => {
                timeout_error.set(EditError::InvalidDraft);
                return Err(read_validation_error(&response).await.into());
            }
            503 => return Err(EditError::AccessUnavailable.into()),
            _ => return Err(EditError::HostFault.into()),
        }
        let text = JsFuture::from(response.text().map_err(|_| EditError::Transport)?)
            .await
            .map_err(|_| EditError::Transport)?
            .as_string()
            .ok_or(EditError::Transport)?;
        if translated.is_none() {
            let value = serde_json::from_str(&text).map_err(|_| EditError::Transport)?;
            return Ok((value, Metadata::default()));
        }
        let reply: serde_json::Value =
            serde_json::from_str(&text).map_err(|_| EditError::Transport)?;
        if reply.get("errors").is_some() {
            timeout_error.set(EditError::InvalidDraft);
        }
        let call = translated.as_ref().expect("translated operation");
        let (value, meta) = decode_result(call, &reply)?;
        Ok((
            value,
            Metadata {
                editable: meta.editable,
                manageable: meta.manageable,
                revision: meta.board_revision,
                view_revision: meta.view_revision,
                search_revision: meta.search_revision,
            },
        ))
    }
    .boxed_local();
    match futures::future::select(work, executor.timer(deadline).boxed_local()).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(timeout_error.get().into()),
    }
}

/// Send one shared operation request through the browser fetch adapter.
async fn request_op<T: DeserializeOwned>(
    binding: &str,
    spec: boardcraft_client::ops::RequestSpec,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(T, Metadata), EditError> {
    let body = spec.body_text()?;
    request(binding, spec.method, &spec.path, body, executor).await
}

/// Send one shared operation request and decode it with an operation decoder.
async fn request_op_with_decoder<T: DeserializeOwned, E: From<EditError>>(
    binding: &str,
    spec: boardcraft_client::ops::RequestSpec,
    executor: &gpui_kit::BackgroundExecutor,
    decode_result: impl FnOnce(
        &boardcraft_client::gql::Call,
        &serde_json::Value,
    ) -> Result<(T, boardcraft_client::gql::Meta), E>,
) -> Result<(T, Metadata), E> {
    let body = spec.body_text().map_err(E::from)?;
    request_with_decoder(
        binding,
        spec.method,
        &spec.path,
        body,
        executor,
        decode_result,
    )
    .await
}

pub(super) async fn request_op_value<T: DeserializeOwned>(
    binding: &str,
    spec: boardcraft_client::ops::RequestSpec,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<T, EditError> {
    request_op(binding, spec, executor)
        .await
        .map(|(value, _)| value)
}

async fn read_validation_error(response: &Response) -> EditError {
    response_bytes(response, 128)
        .await
        .ok()
        .and_then(|body| {
            std::str::from_utf8(&body)
                .ok()
                .map(EditError::from_validation_body)
        })
        .unwrap_or(EditError::InvalidDraft)
}

async fn response_bytes(response: &Response, limit: usize) -> Result<Vec<u8>, EditError> {
    let stream = response.body().ok_or(EditError::Transport)?;
    let reader =
        web_sys::ReadableStreamDefaultReader::new(&stream).map_err(|_| EditError::Transport)?;
    let mut body = Vec::new();
    loop {
        let result = JsFuture::from(reader.read())
            .await
            .map_err(|_| EditError::Transport)?;
        // A stream read result is a dictionary, not a runtime class.
        let result: web_sys::ReadableStreamReadResult = result.unchecked_into();
        if result.get_done() == Some(true) {
            break;
        }
        let chunk = result
            .get_value()
            .dyn_into::<web_sys::js_sys::Uint8Array>()
            .map_err(|_| EditError::Transport)?;
        // Check the browser chunk before copying any bytes into Rust. The existing
        // request AbortOnDrop cancels the stream on oversize, failure or timeout.
        if chunk.length() as usize > limit - body.len() {
            return Err(EditError::Transport);
        }
        body.extend(chunk.to_vec());
    }
    Ok(body)
}

fn body(value: &impl Serialize) -> Result<Option<String>, EditError> {
    serde_json::to_string(value)
        .map(Some)
        .map_err(|_| EditError::Transport)
}

// Raw byte requests retain the same same-origin, redirect, binding and timeout
// policy as JSON. Stream chunks are bounded before copying into Rust memory.
async fn binary_request(
    binding: &str,
    method: &str,
    path: &str,
    content: Option<&[u8]>,
    limit: usize,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<u8>, EditError> {
    let response_type = if method == "GET" {
        "application/octet-stream"
    } else {
        "application/json"
    };
    binary_request_with_decoder(
        binding,
        method,
        path,
        content.map(|body| ("application/octet-stream", body)),
        (response_type, limit),
        executor,
        |status, body| match status {
            401 => EditError::SessionRejected,
            403 => EditError::PermissionDenied,
            404 => EditError::Missing,
            409 => EditError::Conflict,
            422 => std::str::from_utf8(body)
                .map(EditError::from_validation_body)
                .unwrap_or(EditError::InvalidDraft),
            503 => EditError::AccessUnavailable,
            _ => EditError::HostFault,
        },
    )
    .await
}

async fn binary_request_with_decoder<E: From<EditError>>(
    binding: &str,
    method: &str,
    path: &str,
    content: Option<(&str, &[u8])>,
    (response_type, limit): (&str, usize),
    executor: &gpui_kit::BackgroundExecutor,
    decode_error: fn(u16, &[u8]) -> E,
) -> Result<Vec<u8>, E> {
    let controller = web_sys::AbortController::new().map_err(|_| EditError::Transport)?;
    let _abort = AbortOnDrop(controller.clone());
    let work = async {
        let options = RequestInit::new();
        options.set_method(method);
        options.set_credentials(RequestCredentials::SameOrigin);
        options.set_mode(RequestMode::SameOrigin);
        options.set_redirect(RequestRedirect::Error);
        options.set_signal(Some(&controller.signal()));
        if let Some((_, bytes)) = content {
            let bytes = web_sys::js_sys::Uint8Array::from(bytes);
            options.set_body(bytes.as_ref());
        }
        let request = Request::new_with_str_and_init(&format!("/web/api{path}"), &options)
            .map_err(|_| EditError::Transport)?;
        request
            .headers()
            .set("Boardcraft-Web", binding)
            .map_err(|_| EditError::Transport)?;
        if let Some((content_type, _)) = content {
            request
                .headers()
                .set("Content-Type", content_type)
                .map_err(|_| EditError::Transport)?;
        }
        let window = web_sys::window().ok_or(EditError::Transport)?;
        let response: Response = JsFuture::from(window.fetch_with_request(&request))
            .await
            .map_err(|_| EditError::Transport)?
            .dyn_into()
            .map_err(|_| EditError::Transport)?;
        let status = response.status();
        if status != 200 {
            let body = if response_type == SELECTION_EXPORT_CONTENT_TYPE
                || matches!(status, 400 | 403 | 404 | 409 | 413 | 422)
            {
                response_bytes(&response, 4096).await.unwrap_or_default()
            } else {
                Vec::new()
            };
            return Err(decode_error(status, &body));
        }
        if response
            .headers()
            .get("content-type")
            .ok()
            .flatten()
            .as_deref()
            != Some(response_type)
        {
            return Err(EditError::Transport.into());
        }
        let bytes = response_bytes(&response, limit).await?;
        if bytes.is_empty() && response_type != "application/octet-stream" {
            return Err(EditError::Transport.into());
        }
        Ok(bytes)
    }
    .boxed_local();
    match futures::future::select(
        work,
        executor
            .timer(std::time::Duration::from_secs(12))
            .boxed_local(),
    )
    .await
    {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(EditError::Transport.into()),
    }
}

pub(super) async fn export_sheet(
    binding: &str,
    board: Uuid,
    ids: &[Uuid],
    board_excel: Option<bool>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<u8>, SelectionExportError> {
    let (path, content_type) = boardcraft_client::ops::exports::sheet(board, board_excel);
    let body = serde_json::to_vec(&boardcraft_client::ops::exports::sheet_body(ids))
        .map_err(|_| EditError::Transport)?;
    binary_request_with_decoder(
        binding,
        "POST",
        &path,
        Some(("application/json", &body)),
        (content_type, MAXIMUM_SELECTION_EXPORT_BYTES),
        executor,
        |_, body| SelectionExportError::from_body(body),
    )
    .await
}

pub(super) async fn read_item_files(
    binding: &str,
    board: Uuid,
    item: Uuid,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<FilePage, EditError> {
    let spec = boardcraft_client::ops::files::read_item_files(board, item, offset)?;
    let (page, _): (FilePage, _) = request_op(binding, spec, executor).await?;
    page.checked_item(board, item, offset)
}
pub(super) async fn read_item_file(
    binding: &str,
    board: Uuid,
    item: Uuid,
    file: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<u8>, EditError> {
    binary_request(
        binding,
        "GET",
        &boardcraft_client::ops::files::item_file_path(board, item, file),
        None,
        MAXIMUM_STORED_FILE_BYTES as usize,
        executor,
    )
    .await
}
pub(super) async fn upload_item_file(
    binding: &str,
    board: Uuid,
    item: Uuid,
    input: &UploadItemFile,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<FileEntry, EditError> {
    input.validate()?;
    let bytes = binary_request(
        binding,
        "POST",
        &input.path(board, item),
        Some(input.content.as_slice()),
        8192,
        executor,
    )
    .await?;
    let file: FileEntry = serde_json::from_slice(&bytes).map_err(|_| EditError::Transport)?;
    boardcraft_client::ops::files::checked_uploaded_item_file(file, input)
}
pub(super) async fn remove_item_file(
    binding: &str,
    board: Uuid,
    item: Uuid,
    file: Uuid,
    revision: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), EditError> {
    let spec = boardcraft_client::ops::files::remove_item_file(board, item, file, revision)?;
    let (accepted, _): (bool, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::files::checked_removed(accepted)
}
pub(super) async fn save_board_form(
    binding: &str,
    board: Uuid,
    input: &SaveVisualView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, boardcraft_client::BoardFormError> {
    let spec = boardcraft_client::ops::views::save_board_form(board, input)?;
    let (saved, _): (SavedView, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_board_form,
    )
    .await?;
    boardcraft_client::ops::views::checked_saved_board_form(saved, input)
        .map_err(boardcraft_client::BoardFormError::from)
}
pub(super) async fn submit_board_form(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &boardcraft_client::SubmitBoardForm,
    uploads: &[boardcraft_client::BoardFormUpload],
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::BoardFormResult, boardcraft_client::BoardFormError> {
    use boardcraft_client::{BoardFormError, BoardFormResult, form_submission_multipart};
    boardcraft_client::ops::views::validate_submit_board_form(input)?;
    let path = boardcraft_client::ops::views::submit_board_form_path(board, view);
    let result = if uploads.is_empty() {
        let (result, _): (BoardFormResult, _) = request_op_with_decoder(
            binding,
            boardcraft_client::ops::views::submit_board_form(board, view, input)?,
            executor,
            boardcraft_client::gql::decode_board_form,
        )
        .await?;
        result
    } else {
        let (content_type, bytes) = form_submission_multipart(input, uploads)?;
        let reply = binary_request_with_decoder(
            binding,
            "POST",
            &path,
            Some((&content_type, &bytes)),
            ("application/json", 64 * 1024),
            executor,
            BoardFormError::from_http,
        )
        .await?;
        serde_json::from_slice(&reply).map_err(|_| EditError::Transport)?
    };
    boardcraft_client::ops::views::checked_submitted_board_form(result, board, view, input)
}
pub(super) async fn read_files(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<FilePage, EditError> {
    let spec = boardcraft_client::ops::files::read_files(board, column, item, offset)?;
    let (page, _) = request_op::<FilePage>(binding, spec, executor).await?;
    page.checked(board, column, item, offset)
}
pub(super) async fn upload_file(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    input: &UploadColumnFile,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<FileEntry, EditError> {
    input.validate()?;
    let bytes = binary_request(
        binding,
        "POST",
        &input.path(board, column, item),
        Some(input.content.as_slice()),
        8192,
        executor,
    )
    .await?;
    let file: FileEntry = serde_json::from_slice(&bytes).map_err(|_| EditError::Transport)?;
    boardcraft_client::ops::files::checked_uploaded_file(file, input)
}
pub(super) async fn remove_file(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    file: Uuid,
    input: &RemoveColumnFile,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), EditError> {
    let spec = boardcraft_client::ops::files::remove_file(board, column, item, file, input)?;
    let (accepted, _) = request_op::<bool>(binding, spec, executor).await?;
    boardcraft_client::ops::files::checked_removed(accepted)
}
pub(super) async fn read_file(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    file: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<u8>, EditError> {
    binary_request(
        binding,
        "GET",
        &boardcraft_client::ops::files::file_path(board, column, item, file),
        None,
        MAXIMUM_STORED_FILE_BYTES as usize,
        executor,
    )
    .await
}

pub(super) async fn read_status(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<StatusTable, EditError> {
    let spec = boardcraft_client::ops::status::read_status(board)?;
    let (table, _) = request_op::<StatusTable>(binding, spec, executor).await?;
    boardcraft_client::ops::status::checked_status(table)
}
pub(super) async fn read_columns(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let spec = boardcraft_client::ops::columns::read_columns(board)?;
    let (table, _) = request_op::<ColumnTable>(binding, spec, executor).await?;
    table.checked()
}

pub(super) async fn column_structure(
    binding: &str,
    board: Uuid,
    include_retained: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let spec = boardcraft_client::ops::columns::column_structure(board, include_retained)?;
    let (table, _) = request_op::<ColumnTable>(binding, spec, executor).await?;
    table.checked_structure()
}

pub(super) async fn create_column(
    binding: &str,
    board: Uuid,
    input: &CreateColumn,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, ColumnSaveError> {
    let spec = boardcraft_client::ops::columns::create_column(board, input)?;
    let (table, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_column_save::<ColumnTable>,
    )
    .await?;
    boardcraft_client::ops::columns::checked_created_column(table, input)
        .map_err(boardcraft_client::ColumnSaveError::from)
}
pub(super) async fn reorder_columns(
    binding: &str,
    board: Uuid,
    input: &ReorderColumns,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let spec = boardcraft_client::ops::columns::reorder_columns(board, input)?;
    let (table, _) = request_op::<ColumnTable>(binding, spec, executor).await?;
    boardcraft_client::ops::columns::checked_reordered_columns(table, input)
}
pub(super) async fn set_column_state(
    binding: &str,
    board: Uuid,
    column: Uuid,
    input: &SetColumnState,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let spec = boardcraft_client::ops::columns::set_column_state(board, column, input)?;
    let (table, _) = request_op::<ColumnTable>(binding, spec, executor).await?;
    boardcraft_client::ops::columns::checked_column_state(table, column, input)
}
pub(super) async fn save_dropdown_options(
    binding: &str,
    board: Uuid,
    column: Uuid,
    input: &SaveDropdownOptions,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let spec = boardcraft_client::ops::columns::save_dropdown_options(board, column, input)?;
    let (table, _) = request_op::<ColumnTable>(binding, spec, executor).await?;
    boardcraft_client::ops::columns::checked_dropdown_options(table, column)
}
pub(super) async fn list_users(
    binding: &str,
    query: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<boardcraft_client::DirectoryUser>, EditError> {
    let spec = boardcraft_client::ops::directory::list_users(query)?;
    request_op_value(binding, spec, executor).await
}
pub(super) async fn list_tags(
    binding: &str,
    board: Uuid,
    query: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<String>, EditError> {
    let spec = boardcraft_client::ops::directory::list_tags(board, query)?;
    request_op_value(binding, spec, executor).await
}
pub(super) async fn run_button(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    click_id: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ButtonOutcome, EditError> {
    let spec = boardcraft_client::ops::columns::run_button(board, column, item, click_id)?;
    let (outcome, _) = request_op::<ButtonOutcome>(binding, spec, executor).await?;
    Ok(outcome)
}
pub(super) async fn save_cell(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    edit: &CellEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TypedCell, EditError> {
    let spec = boardcraft_client::ops::columns::save_cell(board, column, item, edit)?;
    let (cell, _) = request_op::<TypedCell>(binding, spec, executor).await?;
    boardcraft_client::ops::columns::checked_saved_cell(cell, column, item, edit)
}

pub(super) async fn read_status_labels(
    binding: &str,
    board: Uuid,
    column: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::StatusLabels, EditError> {
    let spec = boardcraft_client::ops::status::read_status_labels(board, column)?;
    let (labels, _) =
        request_op::<boardcraft_client::StatusLabels>(binding, spec, executor).await?;
    boardcraft_client::ops::status::checked_status_labels(labels, column)
}

pub(super) async fn save_status_label(
    binding: &str,
    board: Uuid,
    column: Uuid,
    key: &str,
    edit: &boardcraft_client::StatusLabelEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::SavedStatusLabel, EditError> {
    let spec = boardcraft_client::ops::status::save_status_label(board, column, key, edit)?;
    let (saved, _) = request_op_with_decoder(
        binding,
        spec,
        executor,
        boardcraft_client::gql::decode_status_label_save,
    )
    .await?;
    saved.checked_choice(key, edit)
}

pub(super) async fn read_status_defaults(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::StatusDefaults, EditError> {
    let spec = boardcraft_client::ops::status::read_status_defaults()?;
    let (defaults, _) =
        request_op::<boardcraft_client::StatusDefaults>(binding, spec, executor).await?;
    boardcraft_client::ops::status::checked_status_defaults(defaults)
}

pub(super) async fn save_status_defaults(
    binding: &str,
    input: &boardcraft_client::SaveStatusDefaults,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_client::StatusDefaults, EditError> {
    let spec = boardcraft_client::ops::status::save_status_defaults(input)?;
    let (saved, _) =
        request_op::<boardcraft_client::StatusDefaults>(binding, spec, executor).await?;
    boardcraft_client::ops::status::checked_saved_status_defaults(input, saved)
}

pub(super) async fn read_view_catalog(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    let spec = boardcraft_client::ops::views::read_view_catalog(board)?;
    let (catalog, _): (ViewCatalog, _) = request_op(binding, spec, executor).await?;
    catalog.checked(board)
}
pub(super) async fn save_board_view(
    binding: &str,
    board: Uuid,
    input: &SaveBoardView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let spec = boardcraft_client::ops::views::save_board_view(board, input)?;
    let (saved, _): (SavedView, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_saved_board_view(saved, board, input)
}
pub(super) async fn duplicate_board_view(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &DuplicateView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let spec = boardcraft_client::ops::views::duplicate_board_view(board, view, input)?;
    let (saved, _): (SavedView, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_duplicate_board_view(saved, board, view, input)
}
pub(super) async fn delete_board_view(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &DeleteView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<bool, EditError> {
    let spec = boardcraft_client::ops::views::delete_board_view(board, view, input)?;
    let (removed, _): (bool, _) = request_op(binding, spec, executor).await?;
    Ok(removed)
}
pub(super) async fn select_board_view(
    binding: &str,
    board: Uuid,
    view: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    let spec = boardcraft_client::ops::views::select_board_view(board, view)?;
    let (catalog, _): (ViewCatalog, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_selected_board_view(catalog, board, view)
}
pub(super) async fn reorder_board_views(
    binding: &str,
    board: Uuid,
    input: &ReorderViews,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    let spec = boardcraft_client::ops::views::reorder_board_views(board, input)?;
    let (catalog, _): (ViewCatalog, _) = request_op(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_reordered_board_views(catalog, board, input)
}
pub(super) async fn read_table_structure(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    let spec = boardcraft_client::ops::table::read_table_structure(board, query)?;
    let (structure, meta): (TableStructure, _) = request_op(binding, spec, executor).await?;
    structure.checked(board, query, meta.meta())
}
pub(super) async fn read_table_window(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    offset: usize,
    limit: usize,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TableWindow, EditError> {
    let spec = boardcraft_client::ops::table::read_table_window(board, query, offset, limit)?;
    let (window, _): (TableWindow, _) = request_op(binding, spec, executor).await?;
    window.checked_view(offset, limit)
}
pub(super) async fn read_projected_table_view_item(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TableWindow, EditError> {
    let spec = boardcraft_client::ops::table::read_projected_table_view_item(board, query, item)?;
    let (window, _): (TableWindow, _) = request_op(binding, spec, executor).await?;
    let window = window.checked_projected_item(item)?;
    let offset = window.offset;
    window.checked_view(offset, 1)
}
pub(super) async fn read_table_group_selection(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    group: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<GroupSelection, EditError> {
    let spec = boardcraft_client::ops::table::read_table_group_selection(board, query, group)?;
    let (selection, _): (GroupSelection, _) = request_op(binding, spec, executor).await?;
    selection.checked_view(group)
}
pub(super) async fn read_table_range_selection(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    anchor: Uuid,
    target: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<RangeSelection, EditError> {
    let spec =
        boardcraft_client::ops::table::read_table_range_selection(board, query, anchor, target)?;
    let (selection, _): (RangeSelection, _) = request_op(binding, spec, executor).await?;
    selection.checked_view(anchor, target)
}
pub(super) async fn map_report(
    binding: &str,
    board: Uuid,
    view: Uuid,
    query: &MapQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MapReport, EditError> {
    let spec = boardcraft_client::ops::views::read_map_report(board, view, query)?;
    let (report, _) = request_op::<MapReport>(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_map_report(report, board, view)
}
pub(super) async fn read_visual_report(
    binding: &str,
    board: Uuid,
    view: Uuid,
    query: &VisualQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<VisualReport, EditError> {
    let spec = boardcraft_client::ops::views::read_visual_report(board, view, query)?;
    let (report, _) = request_op::<VisualReport>(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_visual_report(report, board, view)
}
pub(super) async fn read_chart_report(
    binding: &str,
    board: Uuid,
    view: Uuid,
    query: &VisualQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ChartReport, EditError> {
    let spec = boardcraft_client::ops::views::read_chart_report(board, view, query)?;
    let (report, _) = request_op::<ChartReport>(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_chart_report(report, board, view)
}
pub(super) async fn read_view_facets(
    binding: &str,
    board: Uuid,
    query: &ViewFacetsQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewFacets, EditError> {
    let spec = boardcraft_client::ops::views::read_view_facets(board, query)?;
    request_op_value(binding, spec, executor).await
}
pub(super) async fn read_view_principals(
    binding: &str,
    board: Uuid,
    retained: &[String],
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<ViewPrincipal>, EditError> {
    let spec = boardcraft_client::ops::views::read_view_principals(board, retained)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn save_map_view(
    binding: &str,
    board: Uuid,
    input: &SaveMapView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let spec = boardcraft_client::ops::views::save_map_view(board, input)?;
    let (saved, _) = request_op::<SavedView>(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_saved_map_view(saved, input)
}

pub(super) async fn save_visual_view(
    binding: &str,
    board: Uuid,
    input: &SaveVisualView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let spec = boardcraft_client::ops::views::save_visual_view(board, input)?;
    let (saved, _) = request_op::<SavedView>(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_saved_visual_view(saved, input)
}

pub(super) async fn create_kanban_item(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &CreateKanbanItem,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    let spec = boardcraft_client::ops::views::create_kanban_item(board, view, input)?;
    let (saved, _) = request_op::<SavedItem>(binding, spec, executor).await?;
    boardcraft_client::ops::views::checked_created_kanban_item(saved, input)
}

pub(super) async fn set_status(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    edit: &StatusEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<StatusCell, EditError> {
    let spec = boardcraft_client::ops::status::set_status(board, column, item, edit)?;
    let (saved, _) = request_op::<StatusCell>(binding, spec, executor).await?;
    boardcraft_client::ops::status::checked_status_cell(saved, item, edit)
}

#[cfg(target_family = "wasm")]
pub(super) async fn resolve(binding: &str, executor: &gpui_kit::BackgroundExecutor) -> Resolution {
    match request::<serde_json::Value>(binding, "GET", "/session", None, executor).await {
        Ok(_) => Resolution::Accepted,
        Err(EditError::SessionRejected) => Resolution::Rejected,
        Err(_) => Resolution::Unavailable,
    }
}
#[cfg(target_family = "wasm")]
pub(super) async fn request_password_reset(
    login: String,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<bool, EditError> {
    request::<bool>(
        "login",
        "POST",
        "/session/forgot-password",
        body(&serde_json::json!({"login":login}))?,
        executor,
    )
    .await
    .map(|(sent, _)| sent)
}
#[cfg(target_family = "wasm")]
pub(super) enum Login {
    Account(Credentials),
    Setup(boardcraft_client::WorkspaceSetup),
}
#[cfg(target_family = "wasm")]
pub(super) async fn sign_in(
    credentials: &Login,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(String, Option<Uuid>), EditError> {
    let (binding, board) = match credentials {
        Login::Account(login) => (
            request::<String>("login", "POST", "/session", body(login)?, executor)
                .await?
                .0,
            None,
        ),
        Login::Setup(setup) => {
            let ((binding, board), _) = request::<(String, Uuid)>(
                "login",
                "POST",
                "/session/setup",
                body(setup)?,
                executor,
            )
            .await?;
            (binding, Some(board))
        }
    };
    Uuid::parse_str(&binding).map_err(|_| EditError::Transport)?;
    Ok((binding, board))
}
#[cfg(target_family = "wasm")]
pub(super) async fn logout(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), EditError> {
    request::<serde_json::Value>(binding, "POST", "/session/logout", None, executor)
        .await
        .map(|_| ())
}
#[cfg(target_family = "wasm")]
pub(super) async fn list(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<BoardRecord>, EditError> {
    let spec = boardcraft_client::ops::workspace::list_boards()?;
    request_op::<BoardCatalog>(binding, spec, executor)
        .await
        .map(|(catalog, _)| catalog.boards)
}
pub(super) async fn name_for_retry(
    binding: &str,
    board: Uuid,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    let spec = boardcraft_client::ops::table::name_for_retry(board, item)?;
    let (row, meta) = request_op::<SavedItem>(binding, spec, executor).await?;
    boardcraft_client::ops::table::checked_name_for_retry(row, meta.editable, item)
}
pub(super) async fn table(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    let spec = boardcraft_client::ops::table::snapshot(board)?;
    let (groups, meta) = request_op::<Vec<MainTableGroup>>(binding, spec, executor).await?;
    boardcraft_client::ops::table::checked_snapshot(groups, meta.meta())
}

pub(super) async fn table_structure(
    binding: &str,
    board: Uuid,
    search: &str,
    filters: &ViewFilters,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    let spec = boardcraft_client::ops::table::table_structure(board, search, filters)?;
    let (groups, meta) = request_op::<Vec<MainTableGroup>>(binding, spec, executor).await?;
    boardcraft_client::ops::table::checked_structure_snapshot(groups, meta.meta())
}

pub(super) async fn table_window(
    binding: &str,
    board: Uuid,
    offset: usize,
    limit: usize,
    search: &str,
    filters: &ViewFilters,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TableWindow, EditError> {
    let spec = boardcraft_client::ops::table::table_window(board, offset, limit, search, filters)?;
    let (window, _) = request_op::<TableWindow>(binding, spec, executor).await?;
    window.checked(offset, limit)
}

pub(super) async fn projected_table_item(
    binding: &str,
    board: Uuid,
    item: Uuid,
    search: &str,
    filters: &ViewFilters,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TableWindow, EditError> {
    let spec = boardcraft_client::ops::table::projected_table_item(board, item, search, filters)?;
    let (window, _) = request_op::<TableWindow>(binding, spec, executor).await?;
    window.checked_projected_item(item)
}

pub(super) async fn group_selection(
    binding: &str,
    board: Uuid,
    group: &str,
    search: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<GroupSelection, EditError> {
    let spec = boardcraft_client::ops::table::group_selection(board, group, search)?;
    let (selection, _) = request_op::<GroupSelection>(binding, spec, executor).await?;
    selection.checked(group, search)
}

pub(super) async fn range_selection(
    binding: &str,
    board: Uuid,
    anchor: Uuid,
    target: Uuid,
    search: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<RangeSelection, EditError> {
    let spec = boardcraft_client::ops::table::range_selection(board, anchor, target, search)?;
    let (selection, _) = request_op::<RangeSelection>(binding, spec, executor).await?;
    selection.checked(anchor, target, search)
}

pub(super) async fn command(
    binding: &str,
    board: Uuid,
    command: &TableCommand,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), EditError> {
    let spec = boardcraft_client::ops::table::command(board, command)?;
    let (saved, _) = request_op::<serde_json::Value>(binding, spec, executor).await?;
    command.acknowledge(board, &saved)
}
pub(super) async fn recovery(
    binding: &str,
    board: Uuid,
    recovery: RecoveryRequest,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ArchiveRead, EditError> {
    let spec = boardcraft_client::ops::archive::recovery(board, &recovery)?;
    let (read, _) = request_op::<ArchiveRead>(binding, spec, executor).await?;
    read.checked_for(&recovery)
}
pub(super) async fn rename(
    binding: &str,
    board: Uuid,
    item: Uuid,
    edit: &NameEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    let spec = boardcraft_client::ops::table::rename_item(board, item, edit)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn automation_catalog(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationCatalog, EditError> {
    let spec = boardcraft_client::ops::automation::catalog(board)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn automation_rules(
    binding: &str,
    board: Uuid,
    archived: bool,
    offset: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<AutomationRule>, EditError> {
    let spec = boardcraft_client::ops::automation::rules(board, archived, offset)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn save_automation_rule(
    binding: &str,
    board: Uuid,
    input: &SaveAutomationRule,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    let spec = boardcraft_client::ops::automation::save(board, input)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn resolve_automation_rule(
    binding: &str,
    board: Uuid,
    input: &boardcraft_client::ResolveAutomationRule,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    let spec = boardcraft_client::ops::automation::resolve(board, input)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn set_automation_enabled(
    binding: &str,
    board: Uuid,
    id: &str,
    expected_revision: i64,
    enabled: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    let spec =
        boardcraft_client::ops::automation::set_enabled(board, id, expected_revision, enabled)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn set_automation_archived(
    binding: &str,
    board: Uuid,
    id: &str,
    expected_revision: i64,
    archived: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    let spec =
        boardcraft_client::ops::automation::set_archived(board, id, expected_revision, archived)?;
    request_op_value(binding, spec, executor).await
}

pub(super) async fn automation_history(
    binding: &str,
    board: Uuid,
    rule_id: Option<&str>,
    offset: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationHistory, EditError> {
    let spec = boardcraft_client::ops::automation::history(board, rule_id, offset)?;
    request_op_value(binding, spec, executor).await
}
