//! Same-origin transport; the host alone holds the account bearer.
use boardcraft_mobile_edit_client::{
    ArchiveRead, AutomationCatalog, AutomationHistory, AutomationRule, ButtonOutcome, CellEdit,
    ChartReport, ColumnSaveError, ColumnState, ColumnTable, CreateColumn, CreateKanbanItem,
    EditError, FileEntry, FilePage, GroupSelection, MAXIMUM_STORED_FILE_BYTES, MainTableGroup,
    MainTableRead, MapQuery, MapReport, NameEdit, RangeSelection, RecoveryRequest,
    RemoveColumnFile, ReorderColumns, SaveAutomationRule, SaveDropdownOptions, SaveMapView,
    SaveVisualView, SavedItem, SavedView, SetColumnState, StatusCell, StatusEdit, StatusTable,
    TableCommand, TableWindow, TypedCell, UploadColumnFile, UploadItemFile, ViewFacets,
    ViewFacetsQuery, ViewFilters, ViewPrincipal, VisualQuery, VisualReport,
};
use boardcraft_mobile_edit_client::{
    ChangeDecoder, ChangeEvent, ChangeTimeSession, ConnectionBoardPage, ConnectionCell,
    ConnectionItemPage, ConnectionPreview, MirrorBoardChoice, SaveBoardConnections,
    TimeSessionOutcome, TrackedHistory, checked_mirror_choices,
};
use boardcraft_mobile_edit_client::{
    DeleteView, DuplicateView, ReorderViews, SaveBoardView, TableStructure, TableViewQuery,
    ViewCatalog,
};
use boardcraft_mobile_edit_client::{
    ExtractionAvailability, ExtractionError, ExtractionRequest, ExtractionResult,
    SaveExtractedValue,
};
use boardcraft_mobile_edit_client::{
    ItemImportConfig, ItemImportError, ItemImportRecord, MAXIMUM_ITEM_IMPORT_RESPONSE,
    item_import_upload_path,
};
use boardcraft_mobile_edit_client::{
    MAXIMUM_SELECTION_EXPORT_BYTES, SELECTION_EXPORT_CONTENT_TYPE, SelectionExportError,
};
use futures::{FutureExt, future::Either};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

pub(super) async fn monday_account_details(binding: &str, run_id: String, team: bool, search: String, offset: i32, executor: &gpui_kit::BackgroundExecutor) -> Result<boardcraft_mobile_edit_client::AccountImportDetails, ItemImportError> {
    item_import_request(binding, "POST", "/navigation/monday-account/details", Some(serde_json::json!({"runId":run_id,"team":team,"search":search,"offset":offset}).to_string()), executor).await
}
pub(super) async fn monday_account_file(binding: &str, run_id: String, path: String, executor: &gpui_kit::BackgroundExecutor) -> Result<String, ItemImportError> {
    item_import_request(binding, "POST", "/navigation/monday-account/file", Some(serde_json::json!({"runId":run_id,"path":path}).to_string()), executor).await
}
pub(super) async fn monday_account_catalog(binding: &str, executor: &gpui_kit::BackgroundExecutor) -> Result<boardcraft_mobile_edit_client::AccountImportCatalog, ItemImportError> {
    item_import_request(binding, "GET", "/navigation/monday-account/catalog", None, executor).await
}
pub(super) async fn upload_monday_account_chunk(binding: &str, upload_id: Uuid, file_name: String, offset: u64, total: u64, bytes: Vec<u8>, cancel: bool, executor: &gpui_kit::BackgroundExecutor) -> Result<String, ItemImportError> {
    let body = boardcraft_mobile_edit_client::account_chunk_body(upload_id, file_name, offset, total, bytes, cancel)?;
    item_import_request(binding, "POST", "/navigation/monday-account/chunk", Some(body.to_string()), executor).await
}

pub(super) async fn monday_account_progress(
    binding: &str,
    cancel: bool,
    paused: Option<bool>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, ItemImportError> {
    item_import_request(
        binding,
        "POST",
        "/navigation/monday-account/progress",
        Some(serde_json::json!({"cancel": cancel, "paused": paused}).to_string()),
        executor,
    )
    .await
}

pub(super) async fn import_monday_account(
    binding: &str,
    file_name: &str,
    subdomain: &str,
    skip_existing: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, ItemImportError> {
    item_import_request(
        binding,
        "POST",
        "/navigation/monday-account",
        Some(serde_json::json!({
            "fileName": file_name, "subdomain": subdomain, "skipExisting": skip_existing
        }).to_string()),
        executor,
    )
    .await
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
    record.checked(id)
}

pub(super) async fn read_item_import(
    binding: &str,
    board: Uuid,
    id: Uuid,
    header_row: u32,
    sheet: Option<&str>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ItemImportRecord, ItemImportError> {
    let record: ItemImportRecord = item_import_request(
        binding,
        "GET",
        &boardcraft_mobile_edit_client::gql::item_import_path(board, id, header_row, sheet),
        None,
        executor,
    )
    .await?;
    record.checked(id)
}

pub(super) async fn recent_item_imports(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<ItemImportRecord>, ItemImportError> {
    item_import_request(
        binding,
        "GET",
        &format!("/navigation/item-imports/{board}"),
        None,
        executor,
    )
    .await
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
    let record: ItemImportRecord = item_import_request(
        binding,
        "POST",
        &boardcraft_mobile_edit_client::gql::item_import_validation_path(
            board, id, revision, new_board_name,
        ),
        body(config)?,
        executor,
    )
    .await?;
    record.checked(id)
}

pub(super) async fn apply_item_import(
    binding: &str,
    board: Uuid,
    id: Uuid,
    revision: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ItemImportRecord, ItemImportError> {
    let record: ItemImportRecord = item_import_request(
        binding,
        "POST",
        &format!("/navigation/item-imports/{board}/{id}/apply?revision={revision}"),
        None,
        executor,
    )
    .await?;
    record.checked(id)
}

async fn item_import_request<T: DeserializeOwned>(
    binding: &str,
    method: &str,
    path: &str,
    input: Option<String>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<T, ItemImportError> {
    request_with_decoder(
        binding,
        method,
        path,
        input,
        executor,
        boardcraft_mobile_edit_client::gql::decode_item_import,
    )
    .await
    .map(|(value, _)| value)
}

pub(super) async fn extraction_availability(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ExtractionAvailability, EditError> {
    let (availability, _) = request(
        binding,
        "GET",
        "/navigation/columns/extraction-availability",
        None,
        executor,
    )
    .await?;
    Ok(availability)
}

pub(super) async fn run_column_extraction(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    input: &ExtractionRequest,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ExtractionResult, ExtractionError> {
    let (result, _) = request_with_decoder(
        binding,
        "POST",
        &format!("/navigation/columns/{board}/{column}/{item}/run-extraction"),
        body(input)?,
        executor,
        boardcraft_mobile_edit_client::gql::decode_extraction::<ExtractionResult>,
    )
    .await?;
    result.checked(input)
}

pub(super) async fn save_extracted_value(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    input: &SaveExtractedValue,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TypedCell, ExtractionError> {
    let (cell, _) = request_with_decoder(
        binding,
        "PUT",
        &format!("/navigation/columns/{board}/{column}/{item}/extracted-value"),
        body(input)?,
        executor,
        boardcraft_mobile_edit_client::gql::decode_extraction::<TypedCell>,
    )
    .await?;
    input.checked_cell(item, column, cell)
}

pub(super) async fn time_tracking_history(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TrackedHistory, EditError> {
    let (history, _): (TrackedHistory, _) = request(
        binding,
        "GET",
        &format!("/navigation/columns/{board}/{column}/{item}/time-sessions?offset={offset}"),
        None,
        executor,
    )
    .await?;
    history.checked()
}

pub(super) async fn change_time_session(
    binding: &str,
    board: Uuid,
    item: Uuid,
    column: Uuid,
    input: &ChangeTimeSession,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TimeSessionOutcome, EditError> {
    let (outcome, _) = request_with_decoder(
        binding,
        "POST",
        &format!("/navigation/columns/{board}/{column}/{item}/time-sessions"),
        body(input)?,
        executor,
        boardcraft_mobile_edit_client::gql::decode_time_session,
    )
    .await?;
    outcome.checked(item, column)
}

pub(super) async fn mirror_choices(
    binding: &str,
    board: Uuid,
    connection_column: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<MirrorBoardChoice>, EditError> {
    let (choices, _) = request(
        binding,
        "GET",
        &format!("/navigation/columns/{board}/{connection_column}/mirror-choices"),
        None,
        executor,
    )
    .await?;
    checked_mirror_choices(choices)
}

pub(super) async fn connection_preview(
    binding: &str,
    board: Uuid,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionPreview, EditError> {
    let (preview, _): (ConnectionPreview, _) = request(
        binding,
        "GET",
        &format!("/navigation/connections/{board}/preview/{item}"),
        None,
        executor,
    )
    .await?;
    preview.checked(board, item)
}

pub(super) async fn connection_boards(
    binding: &str,
    board: Uuid,
    search: &str,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionBoardPage, EditError> {
    let (page, _): (ConnectionBoardPage, _) = request(
        binding,
        "GET",
        &format!(
            "/navigation/connections/{board}/boards?search={}&offset={offset}",
            boardcraft_mobile_edit_client::encode_query(search)
        ),
        None,
        executor,
    )
    .await?;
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
    let (page, _): (ConnectionItemPage, _) = request(binding, "GET", &format!("/navigation/connections/{board}/{column}/items?target_board={target_board}&search={}&offset={offset}", boardcraft_mobile_edit_client::encode_query(search)), None, executor).await?;
    page.checked(target_board, offset)
}
pub(super) async fn connection_cell(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ConnectionCell, EditError> {
    let (cell, _): (ConnectionCell, _) = request(
        binding,
        "GET",
        &format!("/navigation/connections/{board}/{column}/{item}"),
        None,
        executor,
    )
    .await?;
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
    let (cell, _): (ConnectionCell, _) = request(
        binding,
        "PUT",
        &format!("/navigation/connections/{board}/{column}/{item}"),
        Some(serde_json::to_string(input).map_err(|_| EditError::InvalidDraft)?),
        executor,
    )
    .await?;
    let cell = cell.checked()?;
    if cell.item_revision < input.item_revision || cell.column_revision != input.column_revision {
        return Err(EditError::Transport);
    }
    Ok(cell)
}
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestCredentials, RequestInit, RequestMode, RequestRedirect, Response};

#[cfg(target_family = "wasm")]
use boardcraft_mobile_edit_client::{BoardCatalog, BoardRecord, Credentials};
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
        boardcraft_mobile_edit_client::gql::decode,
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
        &boardcraft_mobile_edit_client::gql::Call,
        &serde_json::Value,
    ) -> Result<(T, boardcraft_mobile_edit_client::gql::Meta), E>,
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
        "/session" | "/session/logout" | "/session/forgot-password"
    );
    let translated = if plain {
        None
    } else {
        Some(boardcraft_mobile_edit_client::gql::translate(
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
    match futures::future::select(
        work,
        executor.timer(deadline).boxed_local(),
    )
    .await
    {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(timeout_error.get().into()),
    }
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

/// Same-origin navigation I/O for shared screens beyond the board table.
#[cfg(target_family = "wasm")]
pub(super) async fn navigation_request<T: DeserializeOwned>(
    binding: &str,
    method: &str,
    path: &str,
    body: Option<String>,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<T, EditError> {
    request(binding, method, path, body, executor)
        .await
        .map(|(value, _)| value)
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
    let (endpoint, content_type) = match board_excel {
        None => ("export", SELECTION_EXPORT_CONTENT_TYPE),
        Some(false) => ("export.csv", SELECTION_EXPORT_CONTENT_TYPE),
        Some(true) => (
            "export.xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
    };
    let body = serde_json::to_vec(&serde_json::json!({"itemIds": ids}))
        .map_err(|_| EditError::Transport)?;
    binary_request_with_decoder(
        binding,
        "POST",
        &format!("/api/boards/{board}/{endpoint}"),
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
    let (page, _): (FilePage, _) = request(
        binding,
        "GET",
        &format!("/navigation/item-files/{board}/{item}?offset={offset}"),
        None,
        executor,
    )
    .await?;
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
        &format!("/navigation/item-files/{board}/{item}/{file}"),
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
    let file = file.checked()?;
    if file.id != input.id || file.size != input.content.len() as u64 || file.post_id.is_some() {
        return Err(EditError::Transport);
    }
    Ok(file)
}
pub(super) async fn remove_item_file(
    binding: &str,
    board: Uuid,
    item: Uuid,
    file: Uuid,
    revision: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), EditError> {
    let (accepted, _): (bool, _) = request(
        binding,
        "DELETE",
        &format!("/navigation/item-files/{board}/{item}/{file}"),
        body(&serde_json::json!({"item_revision":revision}))?,
        executor,
    )
    .await?;
    if accepted {
        Ok(())
    } else {
        Err(EditError::Transport)
    }
}
pub(super) async fn save_board_form(
    binding: &str,
    board: Uuid,
    input: &SaveVisualView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, boardcraft_mobile_edit_client::BoardFormError> {
    let (saved, _): (SavedView, _) = request_with_decoder(
        binding,
        "PUT",
        &format!("/navigation/boards/{board}/visual-views"),
        body(input)?,
        executor,
        boardcraft_mobile_edit_client::gql::decode_board_form,
    )
    .await?;
    if saved.id != input.id
        || saved.revision < 1
        || saved.kind != boardcraft_mobile_edit_client::ViewKind::Form
        || saved
            .settings
            .as_ref()
            .and_then(|settings| settings.form.as_ref())
            .is_none()
    {
        return Err(EditError::Transport.into());
    }
    Ok(saved)
}
pub(super) async fn submit_board_form(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &boardcraft_mobile_edit_client::SubmitBoardForm,
    uploads: &[boardcraft_mobile_edit_client::BoardFormUpload],
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<
    boardcraft_mobile_edit_client::BoardFormResult,
    boardcraft_mobile_edit_client::BoardFormError,
> {
    use boardcraft_mobile_edit_client::{
        BoardFormError, BoardFormResult, form_submission_multipart,
    };
    if input.submission_id.is_nil() || input.expected_revision < 1 {
        return Err(EditError::InvalidDraft.into());
    }
    let path = format!("/navigation/boards/{board}/views/{view}/form-submissions");
    let result = if uploads.is_empty() {
        let (result, _): (BoardFormResult, _) = request_with_decoder(
            binding,
            "POST",
            &path,
            body(input)?,
            executor,
            boardcraft_mobile_edit_client::gql::decode_board_form,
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
    result
        .checked(board, view, input)
        .map_err(BoardFormError::from)
}
pub(super) async fn read_files(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    offset: u32,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<FilePage, EditError> {
    let (page, _) = request::<FilePage>(
        binding,
        "GET",
        &format!("/navigation/files/{board}/{column}/{item}?offset={offset}"),
        None,
        executor,
    )
    .await?;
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
    let file = file.checked()?;
    if file.id != input.id || file.size != input.content.len() as u64 {
        return Err(EditError::Transport);
    }
    Ok(file)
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
    let (accepted, _) = request::<bool>(
        binding,
        "DELETE",
        &format!("/navigation/files/{board}/{column}/{item}/{file}"),
        body(input)?,
        executor,
    )
    .await?;
    if accepted {
        Ok(())
    } else {
        Err(EditError::Transport)
    }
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
        &format!("/navigation/files/{board}/{column}/{item}/{file}"),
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
    let (table, _) = request::<StatusTable>(
        binding,
        "GET",
        &format!("/navigation/status/{board}"),
        None,
        executor,
    )
    .await?;
    if table.cells.iter().any(|cell| cell.revision < 1) {
        return Err(EditError::Transport);
    }
    Ok(table)
}
pub(super) async fn read_columns(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let (table, _) = request::<ColumnTable>(
        binding,
        "GET",
        &format!("/navigation/columns/{board}"),
        None,
        executor,
    )
    .await?;
    table.checked()
}

pub(super) async fn column_structure(
    binding: &str,
    board: Uuid,
    include_retained: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let suffix = if include_retained { "/selection" } else { "" };
    let (table, _) = request::<ColumnTable>(
        binding,
        "GET",
        &format!("/navigation/columns/{board}/structure{suffix}"),
        None,
        executor,
    )
    .await?;
    table.checked_structure()
}

pub(super) async fn create_column(
    binding: &str,
    board: Uuid,
    input: &CreateColumn,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, ColumnSaveError> {
    let (table, _) = request_with_decoder(
        binding,
        "POST",
        &format!("/navigation/columns/{board}"),
        body(input)?,
        executor,
        boardcraft_mobile_edit_client::gql::decode_column_save::<ColumnTable>,
    )
    .await?;
    let table = table.checked()?;
    if !table.columns.iter().any(|column| column.id == input.id) {
        return Err(EditError::Transport.into());
    }
    Ok(table)
}
pub(super) async fn reorder_columns(
    binding: &str,
    board: Uuid,
    input: &ReorderColumns,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let (table, _) = request::<ColumnTable>(
        binding,
        "POST",
        &format!("/navigation/columns/{board}/order"),
        body(input)?,
        executor,
    )
    .await?;
    let table = table.checked()?;
    let expected = table
        .columns
        .iter()
        .map(|column| column.id)
        .collect::<Vec<_>>();
    if expected != input.column_ids {
        return Err(EditError::Transport);
    }
    Ok(table)
}
pub(super) async fn set_column_state(
    binding: &str,
    board: Uuid,
    column: Uuid,
    input: &SetColumnState,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let (table, _) = request::<ColumnTable>(
        binding,
        "POST",
        &format!("/navigation/columns/{board}/{column}/state"),
        body(input)?,
        executor,
    )
    .await?;
    let table = table.checked()?;
    let present = table.columns.iter().any(|entry| entry.id == column);
    let hidden = table.hidden_columns.iter().any(|entry| entry.id == column);
    let valid = match input.state {
        ColumnState::Active => present && !hidden,
        ColumnState::Hidden => !present && hidden,
        ColumnState::Deleted => !present && !hidden,
    };
    if !valid {
        return Err(EditError::Transport);
    }
    Ok(table)
}
pub(super) async fn save_dropdown_options(
    binding: &str,
    board: Uuid,
    column: Uuid,
    input: &SaveDropdownOptions,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ColumnTable, EditError> {
    let (table, _) = request::<ColumnTable>(
        binding,
        "PUT",
        &format!("/navigation/columns/{board}/{column}/options"),
        body(input)?,
        executor,
    )
    .await?;
    let table = table.checked()?;
    if !table.columns.iter().any(|entry| entry.id == column) {
        return Err(EditError::Transport);
    }
    Ok(table)
}
pub(super) async fn list_users(
    binding: &str,
    query: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<boardcraft_mobile_edit_client::DirectoryUser>, EditError> {
    let path = if query.is_empty() {
        "/navigation/users".to_owned()
    } else {
        format!("/navigation/users?q={query}")
    };
    let (users, _) = request::<Vec<boardcraft_mobile_edit_client::DirectoryUser>>(
        binding, "GET", &path, None, executor,
    )
    .await?;
    Ok(users)
}
pub(super) async fn list_tags(
    binding: &str,
    board: Uuid,
    query: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<String>, EditError> {
    let path = format!(
        "/navigation/tags/{board}?q={}",
        boardcraft_mobile_edit_client::encode_query(query)
    );
    let (tags, _) = request::<Vec<String>>(binding, "GET", &path, None, executor).await?;
    Ok(tags)
}
pub(super) async fn run_button(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    click_id: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ButtonOutcome, EditError> {
    let (outcome, _) = request::<ButtonOutcome>(
        binding,
        "POST",
        &format!("/navigation/columns/{board}/{column}/{item}/run"),
        body(&serde_json::json!({"click_id": click_id}))?,
        executor,
    )
    .await?;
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
    let (cell, _) = request::<TypedCell>(
        binding,
        "PUT",
        &format!("/navigation/columns/{board}/{column}/{item}"),
        body(edit)?,
        executor,
    )
    .await?;
    let cell = cell.checked()?;
    if cell.column_id != column
        || cell.item_id != item
        || cell.revision < 1
        || cell.revision < edit.revision
        || cell.value.kind() != edit.value.kind()
    {
        return Err(EditError::Transport);
    }
    Ok(cell)
}

pub(super) async fn read_status_labels(
    binding: &str,
    board: Uuid,
    column: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_mobile_edit_client::StatusLabels, EditError> {
    let (labels, _) = request::<boardcraft_mobile_edit_client::StatusLabels>(
        binding,
        "GET",
        &format!("/navigation/status/{board}/{column}/labels"),
        None,
        executor,
    )
    .await?;
    if labels.column_id != column {
        return Err(EditError::Transport);
    }
    Ok(labels)
}

pub(super) async fn save_status_label(
    binding: &str,
    board: Uuid,
    column: Uuid,
    key: &str,
    edit: &boardcraft_mobile_edit_client::StatusLabelEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_mobile_edit_client::SavedStatusLabel, EditError> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(EditError::InvalidDraft);
    }
    let (saved, _) = request_with_decoder(
        binding,
        "PUT",
        &format!("/navigation/status/{board}/{column}/labels/{key}"),
        body(edit)?,
        executor,
        boardcraft_mobile_edit_client::gql::decode_status_label_save,
    )
    .await?;
    saved.checked_choice(key, edit)
}

pub(super) async fn read_status_defaults(
    binding: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_mobile_edit_client::StatusDefaults, EditError> {
    let (defaults, _) = request::<boardcraft_mobile_edit_client::StatusDefaults>(
        binding,
        "GET",
        "/navigation/status-defaults",
        None,
        executor,
    )
    .await?;
    if defaults.revision < 1 {
        return Err(EditError::Transport);
    }
    Ok(defaults)
}

pub(super) async fn save_status_defaults(
    binding: &str,
    input: &boardcraft_mobile_edit_client::SaveStatusDefaults,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<boardcraft_mobile_edit_client::StatusDefaults, EditError> {
    let (defaults, _) = request::<boardcraft_mobile_edit_client::StatusDefaults>(
        binding,
        "PUT",
        "/navigation/status-defaults",
        body(input)?,
        executor,
    )
    .await?;
    input.clone().checked(&defaults)
}

pub(super) async fn read_view_catalog(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    let (catalog, _): (ViewCatalog, _) = request(
        binding,
        "GET",
        &format!("/navigation/boards/{board}/views/catalogue"),
        None,
        executor,
    )
    .await?;
    catalog.checked(board)
}
pub(super) async fn save_board_view(
    binding: &str,
    board: Uuid,
    input: &SaveBoardView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let (saved, _): (SavedView, _) = request(
        binding,
        "PUT",
        &format!("/navigation/boards/{board}/views"),
        body(input)?,
        executor,
    )
    .await?;
    if saved.board_id != board
        || saved.id != input.id
        || (input.expected_revision != 0 && saved.kind != input.kind)
        || saved.revision < 1
    {
        return Err(EditError::Transport);
    }
    Ok(saved)
}
pub(super) async fn duplicate_board_view(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &DuplicateView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let (saved, _): (SavedView, _) = request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/{view}/duplicate"),
        body(input)?,
        executor,
    )
    .await?;
    if saved.board_id != board || saved.id != input.new_id || saved.id == view || saved.revision < 1
    {
        return Err(EditError::Transport);
    }
    Ok(saved)
}
pub(super) async fn delete_board_view(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &DeleteView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<bool, EditError> {
    let (removed, _): (bool, _) = request(
        binding,
        "DELETE",
        &format!("/navigation/boards/{board}/views/{view}"),
        body(input)?,
        executor,
    )
    .await?;
    Ok(removed)
}
pub(super) async fn select_board_view(
    binding: &str,
    board: Uuid,
    view: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    let (catalog, _): (ViewCatalog, _) = request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/{view}/select"),
        None,
        executor,
    )
    .await?;
    let catalog = catalog.checked(board)?;
    if catalog.selected_view_id != view {
        return Err(EditError::Transport);
    }
    Ok(catalog)
}
pub(super) async fn reorder_board_views(
    binding: &str,
    board: Uuid,
    input: &ReorderViews,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewCatalog, EditError> {
    let (catalog, _): (ViewCatalog, _) = request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/reorder"),
        body(input)?,
        executor,
    )
    .await?;
    let catalog = catalog.checked(board)?;
    if catalog
        .views
        .iter()
        .map(|view| view.id)
        .ne(input.ids.iter().copied())
    {
        return Err(EditError::Transport);
    }
    Ok(catalog)
}
pub(super) async fn read_table_structure(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    let (structure, meta): (TableStructure, _) = request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/main-table/structure"),
        body(query)?,
        executor,
    )
    .await?;
    structure.checked(
        board,
        query,
        boardcraft_mobile_edit_client::gql::Meta {
            editable: meta.editable,
            manageable: meta.manageable,
            board_revision: meta.revision,
            view_revision: meta.view_revision,
            search_revision: meta.search_revision,
        },
    )
}
pub(super) async fn read_table_window(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    offset: usize,
    limit: usize,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TableWindow, EditError> {
    let (window, _): (TableWindow, _) = request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/main-table/window/{offset}/{limit}"),
        body(query)?,
        executor,
    )
    .await?;
    window.checked_view(offset, limit)
}
pub(super) async fn read_projected_table_view_item(
    binding: &str,
    board: Uuid,
    query: &TableViewQuery,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<TableWindow, EditError> {
    let (window, _): (TableWindow, _) = request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/main-table/window/0/1?item={item}"),
        body(query)?,
        executor,
    )
    .await?;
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
    let (selection, _): (GroupSelection, _) = request(
        binding,
        "POST",
        &format!(
            "/navigation/boards/{board}/main-table/group-selection?group={}",
            boardcraft_mobile_edit_client::encode_query(group)
        ),
        body(query)?,
        executor,
    )
    .await?;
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
    let (selection, _): (RangeSelection, _) = request(
        binding,
        "POST",
        &format!(
            "/navigation/boards/{board}/main-table/range-selection?anchor={anchor}&target={target}"
        ),
        body(query)?,
        executor,
    )
    .await?;
    selection.checked_view(anchor, target)
}
pub(super) async fn map_report(
    binding: &str,
    board: Uuid,
    view: Uuid,
    query: &MapQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MapReport, EditError> {
    let (report, _) = request::<MapReport>(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/{view}/map"),
        body(query)?,
        executor,
    )
    .await?;
    if report.board_id != board || report.view_id != view || report.view_revision < 1 {
        return Err(EditError::Transport);
    }
    Ok(report)
}
pub(super) async fn read_visual_report(
    binding: &str,
    board: Uuid,
    view: Uuid,
    query: &VisualQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<VisualReport, EditError> {
    let (report, _) = request::<VisualReport>(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/{view}/visual"),
        body(query)?,
        executor,
    )
    .await?;
    if report.board_id != board
        || report.view_id != view
        || report.view_revision < 1
        || report.board_revision < 1
        || report.saved_view.id != view
        || report.saved_view.revision != report.view_revision
        || !matches!(
            report.saved_view.kind,
            boardcraft_mobile_edit_client::ViewKind::Kanban
                | boardcraft_mobile_edit_client::ViewKind::Calendar
                | boardcraft_mobile_edit_client::ViewKind::Timeline
                | boardcraft_mobile_edit_client::ViewKind::Gantt
        )
        || report.saved_view.settings.is_none()
    {
        return Err(EditError::Transport);
    }
    Ok(report)
}
pub(super) async fn read_chart_report(
    binding: &str,
    board: Uuid,
    view: Uuid,
    query: &VisualQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ChartReport, EditError> {
    let (report, _) = request::<ChartReport>(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/{view}/charts"),
        body(query)?,
        executor,
    )
    .await?;
    if report.board_id != board
        || report.view_id != view
        || report.view_revision < 1
        || report.board_revision < 1
        || report.saved_view.id != view
        || report.saved_view.revision != report.view_revision
        || report.saved_view.kind != boardcraft_mobile_edit_client::ViewKind::Charts
        || report.saved_view.settings.is_none()
    {
        return Err(EditError::Transport);
    }
    Ok(report)
}
pub(super) async fn read_view_facets(
    binding: &str,
    board: Uuid,
    query: &ViewFacetsQuery,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ViewFacets, EditError> {
    request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/view-facets"),
        body(query)?,
        executor,
    )
    .await
    .map(|(facets, _)| facets)
}
pub(super) async fn read_view_principals(
    binding: &str,
    board: Uuid,
    retained: &[String],
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<ViewPrincipal>, EditError> {
    request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/view-principals"),
        body(&serde_json::json!({"retained_ids":retained}))?,
        executor,
    )
    .await
    .map(|(principals, _)| principals)
}

pub(super) async fn save_map_view(
    binding: &str,
    board: Uuid,
    input: &SaveMapView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let (saved, _) = request::<SavedView>(
        binding,
        "PUT",
        &format!("/navigation/boards/{board}/map-views"),
        body(input)?,
        executor,
    )
    .await?;
    if saved.id != input.id
        || saved.kind != boardcraft_mobile_edit_client::ViewKind::Map
        || !saved.shared
        || saved.revision < 1
    {
        return Err(EditError::Transport);
    }
    Ok(saved)
}

pub(super) async fn save_visual_view(
    binding: &str,
    board: Uuid,
    input: &SaveVisualView,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedView, EditError> {
    let (saved, _) = request::<SavedView>(
        binding,
        "PUT",
        &format!("/navigation/boards/{board}/visual-views"),
        body(input)?,
        executor,
    )
    .await?;
    if saved.id != input.id || saved.kind != input.kind || !saved.shared || saved.revision < 1 {
        return Err(EditError::Transport);
    }
    Ok(saved)
}

pub(super) async fn create_kanban_item(
    binding: &str,
    board: Uuid,
    view: Uuid,
    input: &CreateKanbanItem,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    let (saved, _) = request::<SavedItem>(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/views/{view}/kanban/items"),
        body(input)?,
        executor,
    )
    .await?;
    if saved.id != input.id || saved.revision < 1 {
        return Err(EditError::Transport);
    }
    Ok(saved)
}

pub(super) async fn set_status(
    binding: &str,
    board: Uuid,
    column: Uuid,
    item: Uuid,
    edit: &StatusEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<StatusCell, EditError> {
    let (saved, _) = request::<StatusCell>(
        binding,
        "PUT",
        &format!("/navigation/status/{board}/{column}/{item}"),
        body(edit)?,
        executor,
    )
    .await?;
    if saved.item_id != item || saved.revision < 1 || saved.revision < edit.revision {
        return Err(EditError::Transport);
    }
    Ok(saved)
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
pub(super) async fn sign_in(
    credentials: &Credentials,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<String, EditError> {
    let (binding, _) =
        request::<String>("login", "POST", "/session", body(credentials)?, executor).await?;
    Uuid::parse_str(&binding).map_err(|_| EditError::Transport)?;
    Ok(binding)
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
    request::<BoardCatalog>(binding, "GET", "/navigation/boards", None, executor)
        .await
        .map(|(catalog, _)| catalog.boards)
}
pub(super) async fn name_for_retry(
    binding: &str,
    board: Uuid,
    item: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    let (row, meta) = request::<SavedItem>(
        binding,
        "GET",
        &format!("/navigation/boards/{board}/items/{item}/name"),
        None,
        executor,
    )
    .await?;
    if !meta.editable {
        return Err(EditError::PermissionDenied);
    }
    if row.id != item || row.revision < 1 {
        return Err(EditError::Transport);
    }
    Ok(row)
}
pub(super) async fn table(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    let (groups, meta) = request::<Vec<MainTableGroup>>(
        binding,
        "GET",
        &format!("/navigation/boards/{board}"),
        None,
        executor,
    )
    .await?;
    MainTableRead::from_response(
        groups,
        meta.revision.ok_or(EditError::Transport)?,
        meta.view_revision.ok_or(EditError::Transport)?,
        meta.editable,
        meta.manageable,
    )
}

pub(super) async fn table_structure(
    binding: &str,
    board: Uuid,
    search: &str,
    filters: &ViewFilters,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<MainTableRead, EditError> {
    let (groups, meta) = request::<Vec<MainTableGroup>>(
        binding,
        "GET",
        &format!(
            "/navigation/boards/{board}/main-table/structure?{}",
            filters.main_table_query(search),
        ),
        None,
        executor,
    )
    .await?;
    Ok(MainTableRead::from_structure_response(
        groups,
        meta.revision.ok_or(EditError::Transport)?,
        meta.view_revision.ok_or(EditError::Transport)?,
        meta.editable,
        meta.manageable,
    )?
    .with_search_revision(meta.search_revision))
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
    let (window, _) = request::<TableWindow>(
        binding,
        "GET",
        &format!(
            "/navigation/boards/{board}/main-table/window/{offset}/{limit}?{}",
            filters.main_table_query(search),
        ),
        None,
        executor,
    )
    .await?;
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
    let (window, _) = request::<TableWindow>(
        binding,
        "GET",
        &format!(
            "/navigation/boards/{board}/main-table/window/0/1?{}&item={item}",
            filters.main_table_query(search),
        ),
        None,
        executor,
    )
    .await?;
    window.checked_projected_item(item)
}

pub(super) async fn group_selection(
    binding: &str,
    board: Uuid,
    group: &str,
    search: &str,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<GroupSelection, EditError> {
    let (selection, _) = request::<GroupSelection>(
        binding,
        "GET",
        &format!(
            "/navigation/boards/{board}/main-table/group-selection?group={}&search={}",
            boardcraft_mobile_edit_client::encode_query(group),
            boardcraft_mobile_edit_client::encode_query(search),
        ),
        None,
        executor,
    )
    .await?;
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
    let (selection, _) = request::<RangeSelection>(
        binding,
        "GET",
        &format!(
            "/navigation/boards/{board}/main-table/range-selection?anchor={anchor}&target={target}&search={}",
            boardcraft_mobile_edit_client::encode_query(search),
        ),
        None,
        executor,
    )
    .await?;
    selection.checked(anchor, target, search)
}

pub(super) async fn command(
    binding: &str,
    board: Uuid,
    command: &TableCommand,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<(), EditError> {
    let (saved, _) = request::<serde_json::Value>(
        binding,
        command.method(),
        &format!("/navigation/boards/{board}{}", command.path()),
        body(&command.body())?,
        executor,
    )
    .await?;
    command.acknowledge(board, &saved)
}
pub(super) async fn recovery(
    binding: &str,
    board: Uuid,
    recovery: RecoveryRequest,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<ArchiveRead, EditError> {
    let (read, _) =
        request::<ArchiveRead>(binding, "GET", &recovery.path(board), None, executor).await?;
    read.checked_for(&recovery)
}
pub(super) async fn rename(
    binding: &str,
    board: Uuid,
    item: Uuid,
    edit: &NameEdit,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<SavedItem, EditError> {
    request(
        binding,
        "PUT",
        &format!("/navigation/boards/{board}/items/{item}/name"),
        body(edit)?,
        executor,
    )
    .await
    .map(|(row, _)| row)
}

pub(super) async fn automation_catalog(
    binding: &str,
    board: Uuid,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationCatalog, EditError> {
    request(
        binding,
        "GET",
        &format!("/navigation/boards/{board}/automation/catalog"),
        None,
        executor,
    )
    .await
    .map(|(catalog, _)| catalog)
}

pub(super) async fn automation_rules(
    binding: &str,
    board: Uuid,
    archived: bool,
    offset: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<Vec<AutomationRule>, EditError> {
    request(
        binding,
        "GET",
        &format!("/navigation/boards/{board}/automation/rules?archived={archived}&offset={offset}"),
        None,
        executor,
    )
    .await
    .map(|(rules, _)| rules)
}

pub(super) async fn save_automation_rule(
    binding: &str,
    board: Uuid,
    input: &SaveAutomationRule,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/automation/rules"),
        body(input)?,
        executor,
    )
    .await
    .map(|(rule, _)| rule)
}

pub(super) async fn resolve_automation_rule(
    binding: &str,
    board: Uuid,
    input: &boardcraft_mobile_edit_client::ResolveAutomationRule,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    request(binding, "POST", &format!("/navigation/boards/{board}/automation/rules/{}/resolve", input.id), body(input)?, executor)
        .await
        .map(|(rule, _)| rule)
}

pub(super) async fn set_automation_enabled(
    binding: &str,
    board: Uuid,
    id: &str,
    expected_revision: i64,
    enabled: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    #[derive(Serialize)]
    struct Edit {
        expected_revision: i64,
        enabled: bool,
    }
    request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/automation/rules/{id}/enabled"),
        body(&Edit {
            expected_revision,
            enabled,
        })?,
        executor,
    )
    .await
    .map(|(rule, _)| rule)
}

pub(super) async fn set_automation_archived(
    binding: &str,
    board: Uuid,
    id: &str,
    expected_revision: i64,
    archived: bool,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationRule, EditError> {
    #[derive(Serialize)]
    struct Edit {
        expected_revision: i64,
        archived: bool,
    }
    request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/automation/rules/{id}/archived"),
        body(&Edit {
            expected_revision,
            archived,
        })?,
        executor,
    )
    .await
    .map(|(rule, _)| rule)
}

pub(super) async fn automation_history(
    binding: &str,
    board: Uuid,
    rule_id: Option<&str>,
    offset: i64,
    executor: &gpui_kit::BackgroundExecutor,
) -> Result<AutomationHistory, EditError> {
    #[derive(Serialize)]
    struct Query<'a> {
        rule_id: Option<&'a str>,
        offset: i64,
    }
    request(
        binding,
        "POST",
        &format!("/navigation/boards/{board}/automation/history"),
        body(&Query { rule_id, offset })?,
        executor,
    )
    .await
    .map(|(history, _)| history)
}
