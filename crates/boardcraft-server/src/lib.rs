//! HTTP application host for authorized board, browser and GraphQL requests.
//! No database configuration crosses HTTP.
mod access;
mod api_keys;
mod mcp;
mod v2;
pub use api_keys::configure_protection;
mod activity;
pub(crate) mod automation_routes;
mod board_organization;
mod column_cells;
mod columns;
mod connections;
mod conversations;
mod directory;
mod files;
mod global_search;
mod graphql;
mod home;
mod integrations;
mod item_import;
mod job_workers;
mod my_work;
pub mod notification_delivery;
mod notifications;
mod pal;
mod quick_search;
mod realtime;
mod scheduled_updates;
mod selection;
mod settings;
mod teams;
mod theme;
mod web_assets;
mod web_session;
mod wire;
mod workspaces;
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::Arc,
    thread,
};

use wire::WireRequest;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use boardcraft_account::Token;
use boardcraft_api::{BOARD_ACCESS_HEADER, ChangeKind, Credentials, NameEdit, SavedItem};
use boardcraft_board::{
    BoardId, ItemId, RenameError, automation, history,
    store::{self, SaveError, StoredItem},
    views,
};
use postgres::{Client, Config, NoTls};
use ring::rand::{SecureRandom, SystemRandom};
use tiny_http::{Header, Method, Response, Server};
use uuid::Uuid;
struct ReadMetadata {
    can_edit: bool,
    owner: bool,
    revision: Option<(i64, i64)>,
}
type ApiResult<E = u16> = Result<(Vec<u8>, Option<ReadMetadata>), E>;

#[derive(Clone)]
enum ApiError {
    PostContent(boardcraft_board::store::conversations::content::RenderError),
    IncomingItemEmailNotConfigured,
    Status(u16),
    ConnectionTextConfirmation,
    DependencyCycle,
    DependencyExists,
    NumberFormat,
    NumberInexact,
    DateClock,
    DateRange,
    EmailFormat,
    PhoneFormat,
    PhoneCountry,
    HourFormat,
    CountryFormat,
    WeekStart,
    LocationFormat,
    LocationCoordinate,
    TimelineRange,
    WorldClockZone,
    DocFormat,
    VoteVoters,
    PeopleVoters,
    DropdownOptions,
    TagsFormat,
    TextLimit,
    LinkFormat,
    ButtonAutomationRequired,
    FormulaInvalid(String),
    MirrorInvalid(String),
    TimeTrackingRejected(u16, &'static str),
    ExtractionInvalid(&'static str),
    ExtractionRejected(u16, &'static str),
    ExtractionUnavailable(&'static str),
    ItemImportRejected(u16, String),
    SelectionRejected(&'static str),
    ViewRejected(&'static str),
    FormRejected(u16, &'static str, String),
    ExportRejected(&'static str),
}

impl From<u16> for ApiError {
    fn from(status: u16) -> Self {
        Self::Status(status)
    }
}

impl ApiError {
    /// The HTTP status and optional typed validation code for this rejection.
    /// HTTP and GraphQL report the same pair; only the envelope differs.
    pub(crate) fn wire(&self) -> (u16, Option<&'static str>) {
        match self {
            Self::PostContent(error) => (422, Some(error.code())),
            Self::IncomingItemEmailNotConfigured => {
                (503, Some("incoming_item_email_not_configured"))
            }
            Self::Status(status) => (*status, None),
            Self::ConnectionTextConfirmation => (422, Some("preserve_connection_text")),
            Self::DependencyCycle => (422, Some("dependency_cycle")),
            Self::DependencyExists => (422, Some("dependency_exists")),
            Self::NumberFormat => (422, Some("number_format")),
            Self::NumberInexact => (422, Some("number_inexact")),
            Self::DateClock => (422, Some("date_clock")),
            Self::DateRange => (422, Some("date_range")),
            Self::EmailFormat => (422, Some("email_format")),
            Self::PhoneFormat => (422, Some("phone_format")),
            Self::PhoneCountry => (422, Some("phone_country")),
            Self::HourFormat => (422, Some("hour_format")),
            Self::CountryFormat => (422, Some("country_format")),
            Self::WeekStart => (422, Some("week_start")),
            Self::LocationFormat => (422, Some("location_format")),
            Self::LocationCoordinate => (422, Some("location_coordinate")),
            Self::TimelineRange => (422, Some("timeline_range")),
            Self::WorldClockZone => (422, Some("world_clock_zone")),
            Self::DocFormat => (422, Some("doc_format")),
            Self::VoteVoters => (422, Some("vote_voters")),
            Self::PeopleVoters => (422, Some("people_voters")),
            Self::DropdownOptions => (422, Some("dropdown_options")),
            Self::TagsFormat => (422, Some("tags_format")),
            Self::TextLimit => (422, Some("text_limit")),
            Self::LinkFormat => (422, Some("link_format")),
            Self::ButtonAutomationRequired => (422, Some("button_automation_required")),
            Self::FormulaInvalid(_) => (422, Some("formula_invalid")),
            Self::MirrorInvalid(_) => (422, Some("mirror_invalid")),
            Self::TimeTrackingRejected(status, _) => (*status, Some("time_tracking_rejected")),
            Self::ExtractionInvalid(_) => (422, Some("extraction_invalid")),
            Self::ExtractionRejected(status, _) => (*status, Some("extraction_rejected")),
            Self::ExtractionUnavailable(_) => (422, Some("extraction_not_configured")),
            Self::ItemImportRejected(status, _) => (*status, Some("item_import_rejected")),
            Self::SelectionRejected(code) => (422, Some(code)),
            Self::ViewRejected(code) => (422, Some(code)),
            Self::FormRejected(status, code, _) => (*status, Some(code)),
            Self::ExportRejected(_) => (400, Some("VALIDATION")),
        }
    }
}

pub struct Host {
    _mail: Option<conversations::mail::Listener>,
    server: Arc<Server>,
    workers: Vec<thread::JoinHandle<()>>,
    jobs: Option<boardcraft_jobs::Runner>,
    pub port: u16,
}

const REQUEST_WORKERS: usize = 4;

/// Stable Review board identity used by the development server and its stored board operations.
pub const REVIEW_OWNER: Uuid = Uuid::from_u128(0x172a0b9a_9e99_48ca_a499_8278376d5271);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Scoped,
    Navigation,
    Web,
}

impl Host {
    pub fn random_password() -> Result<String, String> {
        let mut bytes = [0; 24];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| "cannot generate password")?;
        Ok(URL_SAFE_NO_PAD.encode(bytes))
    }

    /// Only the persistent application provisions a new installation.
    pub fn initialize(
        config: &Config,
        deliver: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut db = config
            .connect(NoTls)
            .map_err(|_| "database connection failed")?;
        // This dedicated connection holds the lock across component migrations.
        // Closing it releases the lock on success and on every error path.
        db.batch_execute("SELECT pg_advisory_lock(hashtext('boardcraft.installation'))")
            .map_err(|_| "cannot lock installation")?;
        db.batch_execute(include_str!("../migrations/0030_installation.sql"))
            .map_err(|_| "cannot record installation state")?;
        Host::migrate(config)?;
        let mut tx = db.transaction().map_err(|_| "cannot start installation")?;
        if tx
            .query_one(
                "SELECT provisioned FROM boardcraft_installation FOR UPDATE",
                &[],
            )
            .map_err(|_| "cannot read installation state")?
            .get::<_, bool>(0)
        {
            return Ok(());
        }
        let password = Self::random_password()?;
        let owner = boardcraft_account::create_initial_owner(&mut tx, &password)
            .map_err(|_| "cannot create initial owner")?;
        boardcraft_board::welcome::create(&mut tx, owner)?;
        tx.execute("UPDATE boardcraft_installation SET provisioned=true", &[])
            .map_err(|_| "cannot record installation")?;
        deliver(&password)?;
        tx.commit()
            .map_err(|_| "installation commit failed; verify credentials before use")?;
        Ok(())
    }

    pub fn start(config: &Config, board: BoardId) -> Result<Self, &'static str> {
        Self::listen(config, board, Mode::Scoped, None, false)
    }

    /// Advertise the caller's visible catalog. Item requests still target only `board`.
    pub fn start_with_navigation(config: &Config, board: BoardId) -> Result<Self, &'static str> {
        Self::listen(config, board, Mode::Navigation, None, false)
    }

    /// Serve the exact-origin web session API without a client asset bundle.
    /// Useful for independent transport and store acceptance checks.
    pub fn start_web_api(config: &Config, board: BoardId) -> Result<Self, &'static str> {
        Self::listen(config, board, Mode::Web, None, false)
    }

    /// Serve the single Trunk-built wasm client at `/web/` and its session API
    /// at `/web/api` on the same ephemeral loopback origin.
    /// Assets are snapshotted before listening; later filesystem edits are not served.
    pub fn start_web(
        config: &Config,
        board: BoardId,
        dist: &std::path::Path,
    ) -> Result<Self, &'static str> {
        let assets = web_assets::Assets::load(dist)?;
        Self::listen(config, board, Mode::Web, Some(assets), false)
    }

    /// Run the migrations for an explicitly configured database.
    pub fn migrate(config: &Config) -> Result<(), &'static str> {
        let mut db = config
            .connect(NoTls)
            .map_err(|_| "database connection failed")?;
        store::migrate(&mut db).map_err(|_| "board migration failed")?;
        boardcraft_jobs::migrate(&mut db).map_err(|_| "job migration failed")?;
        boardcraft_account::migrate(config).map_err(|_| "account migration failed")?;
        access::migrate(&mut db).map_err(|_| "board access migration failed")?;
        Ok(())
    }

    /// Serve the full browser client and the native session routes on one
    /// explicit listener. Used by the persistent application engine.
    pub fn start_application(
        config: &Config,
        bind: SocketAddrV4,
        dist: &std::path::Path,
        deliver: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Self, String> {
        let assets = web_assets::Assets::load(dist)?;
        Self::initialize(config, deliver)?;
        // Leave the legacy single-board routes unbound. The application uses
        // authorized navigation, including when the catalog is empty.
        let scope = BoardId::new(Uuid::new_v4()).unwrap();
        Self::listen_on(
            config,
            scope,
            Mode::Web,
            Some(assets),
            false,
            bind,
            false,
            true,
        )
        .map_err(str::to_owned)
    }
    /// Serve a passwordless local viewer as the fixed synthetic Review owner.
    pub fn start_disposable_viewer(
        config: &Config,
        board: BoardId,
        dist: &std::path::Path,
    ) -> Result<Self, &'static str> {
        let assets = web_assets::Assets::load(dist)?;
        Self::listen(config, board, Mode::Web, Some(assets), true)
    }

    fn listen(
        config: &Config,
        board: BoardId,
        mode: Mode,
        web: Option<web_assets::Assets>,
        disposable_viewer: bool,
    ) -> Result<Self, &'static str> {
        Self::listen_on(
            config,
            board,
            mode,
            web,
            disposable_viewer,
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            true,
            false,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "One private constructor carries the listener mode, assets, bind and independent test/database flags"
    )]
    fn listen_on(
        config: &Config,
        board: BoardId,
        mode: Mode,
        web: Option<web_assets::Assets>,
        disposable_viewer: bool,
        bind: SocketAddrV4,
        require_test_database: bool,
        run_jobs: bool,
    ) -> Result<Self, &'static str> {
        let navigation = mode != Mode::Scoped;
        if require_test_database && config.get_dbname() != Some("boardcraft_test") {
            return Err("expected explicit boardcraft_test database");
        }
        if require_test_database {
            Self::migrate(config)?;
        }
        let mut hub = realtime::Hub::new();
        let jobs = if run_jobs {
            let client = config
                .connect(NoTls)
                .map_err(|_| "job worker database connection failed")?;
            Some(job_workers::start(client, hub.clone())?)
        } else {
            None
        };
        let mut db = config
            .connect(NoTls)
            .map_err(|_| "database connection failed")?;
        if disposable_viewer {
            boardcraft_account::seed_passwordless_owner(
                &mut db,
                REVIEW_OWNER,
                "Review",
                "review@example.invalid",
            )
            .map_err(|_| "cannot seed disposable Review owner")?;
        }
        // Establish every connection before starting workers: a failed startup
        // must not leave a partially running listener behind.
        let mut connections = Vec::with_capacity(REQUEST_WORKERS);
        connections.push(db);
        for _ in 1..REQUEST_WORKERS {
            connections.push(
                config
                    .connect(NoTls)
                    .map_err(|_| "database connection failed")?,
            );
        }
        let server = Arc::new(Server::http(bind).map_err(|_| "configured listener bind failed")?);
        let port = server.server_addr().to_ip().expect("TCP listener").port();

        let mail = if run_jobs {
            conversations::mail::Listener::start(config, &mut hub)?
        } else {
            None
        };
        let web = web.map(Arc::new);
        let sessions = Arc::new(web_session::Sessions::new(port, disposable_viewer));
        let mut workers = Vec::with_capacity(REQUEST_WORKERS);
        for mut db in connections {
            let listener = server.clone();
            let config = config.clone();
            let hub = hub.clone();
            let web = web.clone();
            let sessions = sessions.clone();
            workers.push(thread::spawn(move || {
            while let Ok(mut req) = listener.recv() {
                let wrong_host = (mode == Mode::Web || req.url().split('?').next() == Some("/mcp"))
                    && !sessions.authority_matches(&req);
                if !wrong_host
                    && let Some(assets) = &web
                    && let Some(response) = assets.response(&req)
                {
                    let _ = req.respond(response);
                    continue;
                }
                let path = req.url().to_owned();
                let mut cookie = None;
                let result = if wrong_host {
                    Err(ApiError::Status(403))
                } else if mode == Mode::Web && path == "/web/api/navigation/events" {
                    // The browser subscribes to board freshness hints as well
                    // as its own account changes, exactly like native clients.
                    let actor = sessions.event_actor(&req);
                    realtime::route(&mut db, req, "/navigation/events", actor, &hub, true);
                    continue;
                } else if let Some(route) = path
                    .strip_prefix(web_session::PREFIX)
                    .filter(|route| route.is_empty() || route.starts_with('/'))
                {
                    if mode != Mode::Web {
                        Err(ApiError::Status(404))
                    } else {
                        sessions.dispatch(
                            &mut req,
                            route,
                            &config,
                            &mut db,
                            board,
                            &mut cookie,
                            &hub,
                        )
                    }
                } else if req.headers().iter().any(|h| {
                    h.field.equiv("Boardcraft-Web")
                        || h.field.equiv("Origin")
                        || h.field.equiv("Cookie")
                        || (h.field.equiv("Sec-Fetch-Mode") && path == "/session")
                }) {
                    Err(ApiError::Status(403))
                } else if navigation && path == "/api/imports/account-file" && req.method() == &Method::Post {
                    item_import::stream_account_file(&mut db, req);
                    continue;
                } else if navigation && path.split('?').next() == Some("/navigation/events") {
                    let actor = access::bearer(&req).map(access::Actor::Session);
                    realtime::route(&mut db, req, &path, actor, &hub, true);
                    continue;
                } else {
                    dispatch(&config, &mut db, board, mode, &mut req, &hub, None)};
                let mut response = match result {
                    Ok((body, hint)) => {
                        let accepted = path=="/mcp" && body.is_empty();
                        let mut response = Response::from_data(body).with_header(
                            Header::from_bytes(
                                "Content-Type",
                                if selection::export_board(req.method(), &path).is_some() {
                                    if path.ends_with(".xlsx") {
                                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                                    } else { "text/csv; charset=utf-8" }
                                } else if files::is_content_request(req.method(), &path) {
                                    "application/octet-stream"
                                } else {
                                    "application/json"
                                },
                            )
                            .unwrap(),
                        );
                        if accepted { response=response.with_status_code(202); }
                        if selection::export_board(req.method(), &path).is_some() {
                            response.add_header(Header::from_bytes("Content-Disposition",
                                if path.ends_with(".xlsx") {"attachment; filename=Board.xlsx"}
                                else if path.ends_with(".csv") {"attachment; filename=Board.csv"}
                                else {"attachment; filename=Reference-selected-items.csv; filename*=UTF-8''Reference-selected-items.csv"})
                                .unwrap());
                        }
                        if let Some(ReadMetadata {
                            can_edit,
                            revision,
                            owner,
                        }) = hint
                        {
                            if let Some((revision, view_revision)) = revision {
                                response.add_header(
                                    Header::from_bytes(
                                        "Boardcraft-View-Revision",
                                        view_revision.to_string(),
                                    )
                                    .unwrap(),
                                );
                                response.add_header(
                                    Header::from_bytes(
                                        "Boardcraft-Root-Lifecycle",
                                        if owner { "owner" } else { "read" },
                                    )
                                    .unwrap(),
                                );
                                response.add_header(
                                    Header::from_bytes(
                                        "Boardcraft-Board-Revision",
                                        revision.to_string(),
                                    )
                                    .unwrap(),
                                );
                            }
                            response.add_header(
                                Header::from_bytes(
                                    BOARD_ACCESS_HEADER,
                                    if can_edit { "edit" } else { "read" },
                                )
                                .unwrap(),
                            );
                        }
                        response
                    }
                    Err(ApiError::Status(401)) => Response::from_data(Vec::new())
                        .with_status_code(401)
                        .with_header(Header::from_bytes("WWW-Authenticate", "Bearer").unwrap()),
                    Err(ApiError::Status(status)) => {
                        Response::from_data(Vec::new()).with_status_code(status)
                    }
                    Err(error) => {
                        let (status, code) = error.wire();
                        let body = match (&error, code) {
                            (ApiError::ItemImportRejected(_, message), Some(code))
                            | (ApiError::FormRejected(_,_,message),Some(code)) => {
                                serde_json::json!({ "code": code, "message": message })
                                    .to_string()
                                    .into_bytes()
                            }
                            (ApiError::ExportRejected(message), Some(code)) => {
                                serde_json::json!({ "code": code, "message": message }).to_string().into_bytes()
                            }
                            (_, Some(code)) => format!(r#"{{"code":"{code}"}}"#).into_bytes(),
                            _ => Vec::new(),
                        };
                        Response::from_data(body)
                            .with_status_code(status)
                            .with_header(
                                Header::from_bytes("Content-Type", "application/json").unwrap(),
                            )
                    }
                }
                .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
                if matches!(path.as_str(),"/v2"|"/v2/file"){response.add_header(Header::from_bytes("API-Version","2024-01").unwrap());}
                if let Some(header) = cookie {
                    response.add_header(header);
                }
                // Losing the response does not undo a commit. The caller can read/replay.
                let _ = req.respond(response);
            }
            }));
        }
        Ok(Self {
            _mail: mail,
            server,
            workers,
            jobs,
            port,
        })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.jobs.take();
        for _ in &self.workers {
            self.server.unblock();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn wire(row: StoredItem) -> SavedItem {
    SavedItem {
        group_id: None,
        id: row.id.as_uuid(),
        title: row.title,
        revision: row.revision,
        parent_item_id: row.parent_item_id,
        update_count: row.update_count,
    }
}

fn session(config: &Config, db: &mut Client, req: &mut dyn WireRequest) -> Result<Vec<u8>, u16> {
    match req.method() {
        Method::Post => {
            if web_session::one(req, "Authorization")?.is_some() {
                return Err(403);
            }
            let token = login(config, req)?;
            Ok(serde_json::to_vec(token.encoded()).expect("serializable token"))
        }
        Method::Get => resolve_session(db, &access::bearer(req)?),
        _ => Err(405),
    }
}

fn login(config: &Config, req: &mut dyn WireRequest) -> Result<Token, u16> {
    if web_session::one(req, "Content-Type")?.and_then(|v| v.split(';').next())
        != Some("application/json")
    {
        return Err(415);
    }
    let credentials: Credentials =
        serde_json::from_slice(&read_body(req, 64 * 1024)?).map_err(|_| 400u16)?;
    boardcraft_account::sign_in_with_replacement(
        config,
        &credentials.identifier,
        &credentials.password,
        credentials.new_password.as_deref(),
    )
    .map_err(access::account_status)?
    .ok_or(409)
}

fn resolve_session(db: &mut Client, token: &Token) -> Result<Vec<u8>, u16> {
    boardcraft_account::resolve_on(db, token).map_err(access::account_status)?;
    Ok(b"null".to_vec())
}

fn logout(config: &Config, req: &dyn WireRequest) -> Result<Vec<u8>, u16> {
    if req.method() != &Method::Post {
        return Err(405);
    }
    boardcraft_account::revoke(config, &access::bearer(req)?).map_err(access::account_status)?;
    Ok(b"null".to_vec())
}

fn navigation_boards(
    db: &mut Client,
    req: &dyn WireRequest,
    actor: Result<access::Actor, u16>,
) -> Result<Vec<u8>, u16> {
    if req.method() != &Method::Get {
        return Err(405);
    }
    let actor = actor?;
    let mut tx = db.transaction().map_err(access::navigation_unavailable)?;
    let account = actor.resolve(&mut tx)?;
    let summaries = access::list_visible_boards(&mut tx, account)?;
    tx.commit().map_err(access::navigation_unavailable)?;
    Ok(serde_json::to_vec(&summaries).expect("serializable summaries"))
}

enum ReadShape {
    Flat,
    Grouped,
}

fn grouped_body(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
) -> Result<((i64, i64), Vec<u8>), u16> {
    let (revision, view_revision, groups) =
        store::load_main_table(tx, board).map_err(|err| match err {
            store::GroupReadError::Missing => 404u16,
            store::GroupReadError::TooLarge => 413,
            store::GroupReadError::Database(error) => {
                log::error!(
                    "load_groups board={} sqlstate={:?}",
                    board.as_uuid(),
                    error.code()
                );
                500
            }
        })?;
    let groups: Vec<_> = groups.into_iter().map(|group| serde_json::json!({
        "id": group.id, "name": group.name, "colour": group.colour, "revision":group.revision, "collapsed":group.collapsed, "items": group.items.into_iter().map(wire).collect::<Vec<_>>()
    })).collect();
    Ok((
        (revision, view_revision),
        serde_json::to_vec(&groups).expect("serializable groups"),
    ))
}

/// The HTTP entry point. Product reads and writes are GraphQL operations; the
/// only remaining paths are the GraphQL endpoint itself, session issuance and
/// binary File upload/download.
fn dispatch(
    config: &Config,
    db: &mut Client,
    scoped_board: BoardId,
    mode: Mode,
    req: &mut dyn WireRequest,
    hub: &realtime::Hub,
    session_actor: Option<access::Actor>,
) -> ApiResult<ApiError> {
    let path = req
        .url()
        .strip_prefix(web_session::PREFIX)
        .unwrap_or(req.url())
        .to_owned();
    // GraphQL classifies its selected operation after decoding its POST body.
    // Binary uploads and session changes use the same serialized write lane.
    let _mutation = if !matches!(
        path.as_str(),
        "/graphql" | "/api/imports/graphql" | "/mcp" | "/v2" | "/v2/file"
    ) && req.method() != &Method::Get
    {
        Some(hub.mutations.lock().map_err(|_| ApiError::Status(503))?)
    } else {
        None
    };
    match path.as_str() {
        "/mcp" | "/v2" | "/v2/file" if session_actor.is_none() && mode != Mode::Scoped => {
            let actor = api_keys::authenticate(req, Err(401));
            if path == "/mcp" {
                mcp::route(config, db, req, scoped_board, mode, actor, hub)
            } else {
                v2::route(config, req, scoped_board, mode, actor, hub)
            }
        }
        "/graphql" | "/api/imports/graphql" => {
            let actor = match &session_actor {
                Some(actor) => Ok(actor.clone()),
                None => access::bearer(req).map(access::Actor::Session),
            };
            let actor = if session_actor.is_none() {
                api_keys::authenticate(req, actor)
            } else {
                actor
            };
            graphql::route(config, req, scoped_board, mode, actor, hub)
        }
        "/session/forgot-password" => teams::forgot(db, req).map_err(ApiError::from),
        "/session" => session(config, db, req)
            .map(|body| (body, None))
            .map_err(ApiError::from),
        "/session/logout" => logout(config, req)
            .map(|body| (body, None))
            .map_err(ApiError::from),
        _ if mode != Mode::Scoped && item_import::is_upload(req.method(), &path) => {
            let actor = match &session_actor {
                Some(actor) => actor.clone(),
                None => access::Actor::Session(access::bearer(req)?),
            };
            item_import::upload(db, req, &path, &actor)
        }
        _ if mode != Mode::Scoped
            && path.ends_with("/form-submissions")
            && req.method() == &Method::Post =>
        {
            let actor = match &session_actor {
                Some(actor) => actor.clone(),
                None => access::Actor::Session(access::bearer(req)?),
            };
            view_settings_route(db, req, &path, actor, hub)
        }
        _ if mode != Mode::Scoped && selection::export_board(req.method(), &path).is_some() => {
            let actor = match &session_actor {
                Some(actor) => actor.clone(),
                None => access::Actor::Session(access::bearer(req)?),
            };
            selection::export(db, req, &path, actor)
        }
        _ if mode != Mode::Scoped
            && (files::is_content_request(req.method(), &path)
                || ((path.starts_with("/navigation/files/")
                    || path.starts_with("/navigation/item-files/"))
                    && req.method() == &Method::Post)) =>
        {
            let actor = match &session_actor {
                Some(actor) => Ok(actor.clone()),
                None => access::bearer(req).map(access::Actor::Session),
            };
            let actor = if session_actor.is_none() {
                api_keys::authenticate(req, actor)
            } else {
                actor
            };
            if let Ok(key @ access::Actor::PersonalKey(_)) = &actor {
                let mut tx = db.transaction().map_err(|_| 503u16)?;
                api_keys::admit(&mut tx, key)?;
                tx.commit().map_err(|_| 503u16)?;
            }
            files::route(db, req, &path, actor, hub)
        }
        _ if mode != Mode::Scoped && board_organization::is_route(req.method(), &path) => {
            let actor = match &session_actor {
                Some(actor) => Ok(actor.clone()),
                None => access::bearer(req).map(access::Actor::Session),
            };
            board_organization::route(db, req, &path, actor).map_err(ApiError::from)
        }
        _ if mode != Mode::Scoped && integrations::is_route(req.method(), &path) => {
            let actor = match &session_actor {
                Some(actor) => Ok(actor.clone()),
                None => access::bearer(req).map(access::Actor::Session),
            };
            integrations::route(db, req, &path, actor).map_err(ApiError::from)
        }
        _ => Err(ApiError::Status(404)),
    }
}

/// The path-addressed operation dispatcher. GraphQL resolvers name an operation
/// and this maps it onto the same route the server already implements. It is not
/// reachable over HTTP.
fn operation(
    db: &mut Client,
    scoped_board: BoardId,
    mode: Mode,
    req: &mut dyn WireRequest,
    hub: &realtime::Hub,
    session_actor: Option<access::Actor>,
) -> ApiResult<ApiError> {
    let path = req.url().to_owned();
    let navigation = mode != Mode::Scoped;
    let resolved_actor = match &session_actor {
        Some(actor) => actor.clone(),
        None => access::bearer(req)
            .map(access::Actor::Session)
            .map_err(ApiError::Status)?,
    };
    let actor = || Ok(resolved_actor.clone());

    match path.as_str() {
        "/navigation/directory" if navigation => {
            teams::directory(db, req, resolved_actor.clone(), hub).map_err(ApiError::from)
        }
        "/navigation/boards" if navigation => navigation_boards(db, req, actor())
            .map(|body| (body, None))
            .map_err(ApiError::from),
        _ if navigation && is_view_settings_route(req.method(), &path) => {
            view_settings_route(db, req, &path, resolved_actor.clone(), hub)
        }
        _ if navigation && board_organization::is_route(req.method(), &path) => {
            board_organization::route(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation && integrations::is_route(req.method(), &path) => {
            integrations::route(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/workspaces/") => {
            workspaces::route(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation && path.split('?').next() == Some("/navigation/users") => {
            directory::route(db, req, &path, actor())
                .expect("directory route")
                .map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/captured-activity/") => {
            activity::read_captured_as(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/board-log/") => {
            activity::board_log(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/activity/") => {
            activity::read_as(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/events/items/") => {
            let (path_only, query) = path.split_once('?').unwrap_or((&path, ""));
            realtime::item_body(db, req.method(), path_only, query, actor())
                .map(|body| (body, None))
                .map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/columns/") => {
            column_cells::route(db, req, &path, actor(), hub)
        }
        _ if navigation && path.starts_with("/navigation/conversations/") => {
            conversations::route(db, req, &path, actor(), hub)
        }
        _ if navigation && path.starts_with("/navigation/connections/") => {
            connections::route(db, req, &path, actor(), hub)
        }
        _ if navigation
            && (path.starts_with("/navigation/files/")
                || path.starts_with("/navigation/item-files/")) =>
        {
            files::route(db, req, &path, actor(), hub)
        }
        _ if navigation && path.starts_with("/navigation/tags/") => {
            column_cells::tags(db, req, &path, actor())
        }
        "/navigation/status-defaults" if navigation => {
            columns::status_defaults_route(db, req, actor()).map_err(ApiError::from)
        }
        _ if navigation && path.starts_with("/navigation/status/") => {
            columns::route(db, req, &path, actor(), hub).map_err(ApiError::from)
        }
        _ if navigation
            && path.starts_with("/navigation/boards/")
            && path.contains("/automation/") =>
        {
            automation_routes::route(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation
            && path
                .split('?')
                .next()
                .is_some_and(|path| path.starts_with("/navigation/notifications")) =>
        {
            notifications::route(db, req, &path, actor(), hub).map_err(ApiError::from)
        }
        _ if navigation
            && (path == "/navigation/search" || path.starts_with("/navigation/search/")) =>
        {
            global_search::route(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation
            && matches!(
                path.split('?').next(),
                Some("/navigation/quick-search" | "/navigation/quick-search/visit")
            ) =>
        {
            quick_search::route(db, req, &path, actor()).map_err(ApiError::from)
        }
        _ if navigation
            && path.split('?').next().is_some_and(|path| {
                path == "/navigation/home"
                    || path == "/navigation/theme"
                    || path == "/navigation/profile"
                    || path == "/navigation/profile/title"
                    || path == "/navigation/notification-settings"
                    || path.starts_with("/navigation/boards/")
                        && (path.ends_with("/favorite") || path.ends_with("/visit"))
            }) =>
        {
            home::route(db, req, &path, actor(), hub).map_err(ApiError::from)
        }
        _ if navigation
            && (path == "/navigation/my-work" || path.starts_with("/navigation/my-work/")) =>
        {
            my_work::route(db, req, &path, actor(), hub).map_err(ApiError::from)
        }
        _ if navigation && selection::action(req.method(), &path).is_some() => {
            selection::change(db, req, &path, resolved_actor, hub)
        }
        _ => {
            let shape = if mode == Mode::Web {
                ReadShape::Grouped
            } else {
                ReadShape::Flat
            };
            handle(db, scoped_board, mode, req, &path, actor(), shape, hub).map_err(ApiError::from)
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "The normalized route plan carries its explicit database, scope, request and event hub inputs"
)]
fn handle(
    db: &mut Client,
    scoped_board: BoardId,
    mode: Mode,
    req: &mut dyn WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    shape: ReadShape,
    events: &realtime::Hub,
) -> ApiResult {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let mut path: Vec<_> = route.split('/').collect();
    // Native Archive is opt-in, like the grouped table. Normalize only these
    // lifecycle routes so authorization, queries and commands have one owner.
    let native_archive = mode != Mode::Scoped
        && matches!(
            (req.method(), path.as_slice()),
            (
                Method::Get,
                [
                    "",
                    "navigation",
                    "boards",
                    _,
                    "main-table",
                    "archive" | "trash"
                ]
            ) | (
                Method::Get,
                [
                    "",
                    "navigation",
                    "boards",
                    _,
                    "main-table",
                    "archive",
                    "groups",
                    _,
                    _
                ]
            ) | (
                Method::Post,
                [
                    "",
                    "navigation",
                    "boards",
                    _,
                    "main-table",
                    "items",
                    "archive-selection" | "delete-selection"
                ]
            ) | (
                Method::Post,
                [
                    "",
                    "navigation",
                    "boards",
                    _,
                    "main-table",
                    "items" | "groups",
                    _,
                    "archive" | "restore" | "restore-deleted" | "delete"
                ]
            )
        );
    let native_group_fields = mode != Mode::Scoped
        && matches!(
            (req.method(), path.as_slice()),
            (
                Method::Post,
                ["", "navigation", "boards", _, "main-table", "groups"]
            ) | (
                Method::Put,
                ["", "navigation", "boards", _, "main-table", "groups", _]
            )
        );
    let native_group_order = mode != Mode::Scoped
        && matches!(
            (req.method(), path.as_slice()),
            (
                Method::Post,
                ["", "navigation", "boards", _, "main-table", "group-order"]
            )
        );
    let native_item_placement = mode != Mode::Scoped
        && matches!(
            (req.method(), path.as_slice()),
            (
                Method::Put,
                [
                    "",
                    "navigation",
                    "boards",
                    _,
                    "main-table",
                    "items",
                    _,
                    "group"
                ]
            ) | (
                Method::Post,
                [
                    "",
                    "navigation",
                    "boards",
                    _,
                    "main-table",
                    "items",
                    _,
                    "reorder"
                ]
            )
        );
    if native_archive || native_group_fields || native_group_order || native_item_placement {
        path.remove(4);
    }
    // Opt-in native contract; existing selected and direct reads stay flat.
    let shape = if matches!(
        path.as_slice(),
        ["", "navigation", "boards", _, "main-table"]
    ) && req.method() == &Method::Get
    {
        ReadShape::Grouped
    } else {
        shape
    };
    use access::Operation::*;
    let (requested, operation, target) = match (req.method(), path.as_slice()) {
        (Method::Get, ["", "navigation", "boards", id]) if mode != Mode::Scoped => {
            (id, SelectedRead, None)
        }
        (Method::Get, ["", "navigation", "boards", id, "main-table"]) if mode != Mode::Scoped => {
            (id, SelectedRead, None)
        }
        (Method::Post, ["", "navigation", "boards", board, "main-table-fold"])
            if mode != Mode::Scoped =>
        {
            (board, SelectedWrite, None)
        }
        (Method::Post, ["", "navigation", "boards", board, "main-table", "items"])
            if mode != Mode::Scoped =>
        {
            (board, SelectedWrite, None)
        }
        (
            Method::Put,
            [
                "",
                "navigation",
                "boards",
                board,
                "main-table",
                "items",
                id,
                "name",
            ],
        ) if mode != Mode::Scoped => (board, SelectedWrite, Some(id)),
        (Method::Get, ["", "boards", id]) => (id, ScopedRead, None),
        (
            Method::Post,
            [
                "",
                "navigation",
                "boards",
                board,
                "items",
                "archive-selection" | "delete-selection",
            ],
        ) if matches!(shape, ReadShape::Grouped) || native_archive => (board, SelectedOwner, None),
        (Method::Get, ["", "navigation", "boards", board, "archive" | "trash"])
        | (Method::Get, ["", "navigation", "boards", board, "archive", "groups", _, _])
            if matches!(shape, ReadShape::Grouped) || native_archive =>
        {
            (board, SelectedRead, None)
        }
        (
            Method::Post,
            [
                "",
                "navigation",
                "boards",
                board,
                "groups",
                _,
                "archive" | "restore" | "delete",
            ],
        )
        | (Method::Post, ["", "navigation", "boards", board, "groups" | "group-order"])
        | (Method::Put, ["", "navigation", "boards", board, "groups", _])
            if matches!(shape, ReadShape::Grouped)
                || native_archive
                || native_group_fields
                || native_group_order =>
        {
            (board, SelectedOwner, None)
        }
        (
            Method::Post,
            [
                "",
                "navigation",
                "boards",
                board,
                "items",
                id,
                "archive" | "restore" | "restore-deleted",
            ],
        ) if matches!(shape, ReadShape::Grouped) || native_archive => {
            (board, SelectedOwner, Some(id))
        }
        (Method::Put, ["", "boards", board, "items", id, "name"]) => {
            (board, ScopedRename, Some(id))
        }
        (Method::Get, ["", "navigation", "boards", board, "items", id, "name"])
            if mode == Mode::Web && matches!(shape, ReadShape::Grouped) =>
        {
            (board, SelectedRead, Some(id))
        }
        (Method::Put, ["", "navigation", "boards", board, "items", id, "name"])
            if mode == Mode::Web =>
        {
            (board, SelectedWrite, Some(id))
        }
        (Method::Post, ["", "navigation", "boards", board, "items"])
            if matches!(shape, ReadShape::Grouped) =>
        {
            (board, SelectedWrite, None)
        }
        (Method::Put, ["", "navigation", "boards", board, "items", id, "group"])
            if matches!(shape, ReadShape::Grouped) || native_item_placement =>
        {
            (board, SelectedWrite, Some(id))
        }
        (Method::Post, ["", "navigation", "boards", board, "items", id, "reorder"])
            if matches!(shape, ReadShape::Grouped) || native_item_placement =>
        {
            (board, SelectedWrite, Some(id))
        }
        _ => return Err(404),
    };
    let requested = Uuid::parse_str(requested).map_err(|_| 404u16)?;
    let target = target
        .map(|id| Uuid::parse_str(id).ok().and_then(ItemId::new).ok_or(404u16))
        .transpose()?;
    let actor = actor?;
    // Buffer bounded input before acquiring database locks. Do not return draft
    // validation or board data before the caller has been authorized.
    enum Action {
        Read,
        ReadName(ItemId),
        CreateGroup(Result<CreateGroupDraft, u16>),
        GroupOrder(Result<GroupOrderDraft, u16>),
        Fold(Result<FoldDraft, u16>),
        EditGroup(String, Result<EditGroupDraft, u16>),
        ArchivePage(Option<(i64, i64)>, i32, String),
        TrashPage(i32, String),
        Group(String, store::Lifecycle, Result<GroupDraft, u16>),
        Lifecycle(ItemId, store::Lifecycle, Result<RootDraft, u16>),
        Rename(ItemId, Result<NameEdit, u16>),
        Create(Result<CreateDraft, u16>),
        SelectionLifecycle(store::Lifecycle, Result<SelectionLifecycleDraft, u16>),
        Move(ItemId, Result<MoveDraft, u16>),
        Reorder(ItemId, Result<ReorderDraft, u16>),
    }
    let legacy_value = |key: &str| {
        query.split('&').find_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            (name == key).then(|| value.to_owned())
        })
    };
    let legacy_offset = legacy_value("item_offset")
        .and_then(|value| value.parse::<i32>().ok())
        .unwrap_or(0)
        .clamp(0, 100_000);
    let legacy_search = match legacy_value("search") {
        Some(value) => percent_encoding::percent_decode_str(&value)
            .decode_utf8()
            .map_err(|_| 400u16)?
            .into_owned(),
        None => String::new(),
    };
    let action = match target {
        Some(item) if req.method() == &Method::Get => Action::ReadName(item),
        Some(item) if path.last() == Some(&"archive") => {
            Action::Lifecycle(item, store::Lifecycle::Archive, read_json(req))
        }
        Some(item) if path.last() == Some(&"restore") => {
            Action::Lifecycle(item, store::Lifecycle::Restore, read_json(req))
        }
        Some(item) if path.last() == Some(&"restore-deleted") => {
            Action::Lifecycle(item, store::Lifecycle::RestoreDeleted, read_json(req))
        }
        None if path.get(4) == Some(&"groups") && path.len() == 5 => {
            Action::CreateGroup(read_json(req))
        }
        None if path.get(4) == Some(&"group-order") => {
            Action::GroupOrder(read_json_limit(req, 1024 * 1024))
        }
        None if path.get(4) == Some(&"main-table-fold") => {
            Action::Fold(read_json_limit(req, 1024 * 1024))
        }
        None if path.get(4) == Some(&"groups") => {
            let id = percent_encoding::percent_decode_str(path[5])
                .decode_utf8()
                .map_err(|_| 400u16)?
                .into_owned();
            if path.len() == 6 {
                Action::EditGroup(id, read_json(req))
            } else {
                Action::Group(
                    id,
                    match path[6] {
                        "archive" => store::Lifecycle::Archive,
                        "delete" => store::Lifecycle::Delete,
                        _ => store::Lifecycle::Restore,
                    },
                    read_json(req),
                )
            }
        }
        None if path.get(4) == Some(&"trash") => {
            Action::TrashPage(legacy_offset, legacy_search.clone())
        }
        None if path.get(4) == Some(&"archive") => Action::ArchivePage(
            if path.len() == 8 {
                Some((
                    path[6].parse().map_err(|_| 400u16)?,
                    path[7].parse().map_err(|_| 400u16)?,
                ))
            } else {
                None
            },
            legacy_offset,
            legacy_search.clone(),
        ),
        Some(item) if path.last() == Some(&"reorder") => Action::Reorder(item, read_json(req)),
        Some(item) if path.last() == Some(&"group") => Action::Move(item, read_json(req)),
        Some(item) => Action::Rename(item, read_edit(req)),
        None if matches!(
            path.last(),
            Some(&"archive-selection" | &"delete-selection")
        ) =>
        {
            Action::SelectionLifecycle(
                if path.last() == Some(&"delete-selection") {
                    store::Lifecycle::Delete
                } else {
                    store::Lifecycle::Archive
                },
                read_json_limit(req, 1024 * 1024),
            )
        }
        None if req.method() == &Method::Post => Action::Create(read_json(req)),
        None => Action::Read,
    };
    let isolation = postgres::IsolationLevel::ReadCommitted;
    let mut tx = db
        .build_transaction()
        .isolation_level(isolation)
        .start()
        .map_err(|_| {
            log::error!("begin board request failed board={requested}");
            503u16
        })?;
    let account = actor.resolve(&mut tx)?;
    if matches!(operation, ScopedRead | ScopedRename) && requested != scoped_board.as_uuid() {
        return Err(404);
    }
    let board = BoardId::new(requested).ok_or(404u16)?;
    let can_edit = access::authorize(&mut tx, &account, board, operation)?;
    let owner = account.role == boardcraft_account::Role::Owner;
    let mut revision = None;
    let structure = matches!(
        action,
        Action::GroupOrder(..)
            | Action::EditGroup(..)
            | Action::CreateGroup(..)
            | Action::Group(..)
    )
    .then(|| {
        boardcraft_board::organization::Structure::capture(&mut tx, requested).map_err(|_| 503u16)
    })
    .transpose()?;
    let fold = matches!(action, Action::Fold(_));
    // Publish only the changed rename acknowledged by the transaction.
    let mut renamed = None;
    let mut created_item = None;
    // Every other accepted write is a board freshness hint. Reads and an
    // unchanged rename publish nothing.
    let board_write = !matches!(
        action,
        Action::Read
            | Action::ReadName(_)
            | Action::ArchivePage(..)
            | Action::TrashPage(..)
            | Action::Rename(..)
    );
    let changed_item = target.map(ItemId::as_uuid);
    let body = match action {
        Action::Fold(draft) => {
            let d = draft?;
            let saved = store::set_main_table_fold(
                &mut tx,
                board,
                d.view_revision,
                &d.group_ids,
                d.collapsed,
            )
            .map_err(|e| order_error(e, requested, "set_main_table_fold"))?;
            serde_json::to_vec(&serde_json::json!({"board_id":requested,"view_revision":saved}))
                .unwrap()
        }
        Action::GroupOrder(draft) => {
            let d = draft?;
            store::reorder_groups(&mut tx, board, d.board_revision, &d.group_ids)
                .map_err(|e| order_error(e, requested, "reorder_groups"))?;
            serde_json::to_vec(
                &serde_json::json!({"board_id":requested,"board_revision":d.board_revision+1}),
            )
            .unwrap()
        }
        Action::EditGroup(id, draft) => {
            let d = draft?;
            store::edit_group(
                &mut tx,
                board,
                &id,
                d.board_revision,
                d.group_revision,
                &d.name,
                &d.colour,
            )
            .map_err(|e| order_error(e, requested, "edit_group"))?;
            serde_json::to_vec(&serde_json::json!({"board_id":requested,"group_id":id})).unwrap()
        }
        Action::CreateGroup(draft) => {
            let d = draft?;
            store::create_group(&mut tx, board, &d.id, d.board_revision, &d.name, &d.colour)
                .map_err(|e| order_error(e, requested, "create_group"))?;
            serde_json::to_vec(&serde_json::json!({"board_id":requested,"group_id":d.id})).unwrap()
        }
        Action::Group(group, action, draft) => {
            let d = draft?;
            if matches!(action, store::Lifecycle::Delete) {
                store::delete_group(
                    &mut tx,
                    board,
                    &group,
                    d.board_revision,
                    d.move_items_to_group_id.as_deref(),
                )
                .map_err(|e| order_error(e, requested, "delete_group"))?;
            } else {
                store::transition_group(&mut tx, board, &group, action, d.board_revision)
                    .map_err(|e| order_error(e, requested, "transition_group"))?;
            }
            serde_json::to_vec(&serde_json::json!({"board_id":requested,"group_id":group,"board_revision":d.board_revision+1})).unwrap()
        }
        Action::TrashPage(offset, search) => {
            let gp = store::deleted_groups(&mut tx, board, None)
                .map_err(|e| order_error(e, requested, "deleted_groups"))?;
            let groups:Vec<_>=gp.groups.into_iter().map(|g|serde_json::json!({"id":g.id,"name":g.name,"position":g.position,"revision":g.revision,"deleted":g.deleted})).collect();
            let page = store::search_recovery_inventory(&mut tx, board, true, offset, &search)
                .map_err(|e| order_error(e, requested, "trash_page"))?;
            let items:Vec<_>=page.items.into_iter().map(|r|serde_json::json!({"id":r.id,"title":r.title,"source_id":r.source_id,"group_id":r.group_id,"group_name":r.group_name,"parent_name":r.parent_name,"revision":r.revision,"state":r.state,"effective_state":2,"restorable":owner && r.group_active && r.state==2,"group_active":r.group_active})).collect();
            let columns:Vec<_>=store::recovery_columns(&mut tx, board)
                .map_err(|e| order_error(e, requested, "recovery_columns"))?
                .into_iter()
                .map(|c|serde_json::json!({"id":c.id,"title":c.title,"kind":c.kind,"state":c.state}))
                .collect();
            serde_json::to_vec(&serde_json::json!({"board_revision":page.revision,"can_manage":owner,"total":page.total,"has_more":page.total>i64::from(offset)+items.len() as i64,"item_offset":offset,"items":items,"groups":groups,"next_group_offset":gp.next_offset,"columns":columns})).unwrap()
        }
        Action::ArchivePage(cursor, offset, search) => {
            let gp = store::archived_groups(&mut tx, board, cursor)
                .map_err(|e| order_error(e, requested, "archived_groups"))?;
            let groups:Vec<_>=gp.groups.into_iter().map(|g|serde_json::json!({"id":g.id,"name":g.name,"position":g.position,"revision":g.revision,"deleted":g.deleted})).collect();
            let page = store::search_recovery_inventory(&mut tx, board, false, offset, &search)
                .map_err(|e| order_error(e, requested, "archive_page"))?;
            let items:Vec<_>=page.items.into_iter().map(|r|serde_json::json!({"id":r.id,"title":r.title,"source_id":r.source_id,"group_id":r.group_id,"group_name":r.group_name,"parent_name":r.parent_name,"revision":r.revision,"state":r.state,"effective_state":1,"restorable":owner && r.group_active,"group_active":r.group_active})).collect();
            let columns:Vec<_>=store::recovery_columns(&mut tx, board)
                .map_err(|e| order_error(e, requested, "recovery_columns"))?
                .into_iter()
                .map(|c|serde_json::json!({"id":c.id,"title":c.title,"kind":c.kind,"state":c.state}))
                .collect();
            serde_json::to_vec(&serde_json::json!({"board_revision":page.revision,"can_manage":owner,"total":page.total,"has_more":page.total>i64::from(offset)+items.len() as i64,"item_offset":offset,"items":items,"groups":groups,"next_group_offset":gp.next_offset,"columns":columns})).unwrap()
        }
        Action::Lifecycle(item, action, draft) => {
            let d = draft?;
            let actor_name = history_actor_name(&mut tx, account.id)?;
            store::transition_root(
                &mut tx,
                account.id,
                &actor_name,
                board,
                item,
                &store::RootCommand {
                    action,
                    operation: d.operation_id,
                    board_revision: d.board_revision,
                    item_revision: d.item_revision,
                },
            )
            .map_err(|e| order_error(e, requested, "transition_root"))?;
            serde_json::to_vec(&serde_json::json!({"operation_id":d.operation_id,"item_id":item.as_uuid(),"board_id":requested})).unwrap()
        }
        Action::SelectionLifecycle(action, draft) => {
            let deleting = matches!(action, store::Lifecycle::Delete);
            let d = draft?;
            let items: Vec<_> = d.items.into_iter().map(|r| (r.id, r.revision)).collect();
            let actor_name = history_actor_name(&mut tx, account.id)?;
            let (result, operation) = if deleting {
                (
                    store::delete_selected_roots(
                        &mut tx,
                        account.id,
                        &actor_name,
                        board,
                        d.operation_id,
                        d.board_revision,
                        &items,
                    ),
                    "delete_selected_roots",
                )
            } else {
                (
                    store::archive_selected_roots(
                        &mut tx,
                        account.id,
                        &actor_name,
                        board,
                        d.operation_id,
                        d.board_revision,
                        &items,
                    ),
                    "archive_selected_roots",
                )
            };
            let affected = result.map_err(|e| order_error(e, requested, operation))?;
            serde_json::to_vec(&serde_json::json!({"board_id":requested,"operation_id":d.operation_id,"affected_ids":affected})).unwrap()
        }
        Action::Reorder(item, draft) => {
            let draft = draft?;
            let command = store::Reorder {
                operation: draft.operation_id,
                group: &draft.group_id,
                anchor: draft.anchor_id,
                after: matches!(draft.side, Side::After),
                board_revision: draft.board_revision,
                item_revision: draft.item_revision,
            };
            store::reorder_group_item(&mut tx, account.id, board, item, &command)
                .map_err(|err| order_error(err, requested, "reorder_group_item"))?;
            serde_json::to_vec(&serde_json::json!({"operation_id":draft.operation_id,"board_id":requested,"item_id":item.as_uuid()})).unwrap()
        }
        Action::Create(draft) => {
            let draft = draft?;
            let item = ItemId::new(draft.id).ok_or(422u16)?;
            let created = match draft.parent_item_id {
                Some(parent) => {
                    let parent = ItemId::new(parent).ok_or(422u16)?;
                    store::create_subitem(&mut tx, board, parent, item, account.id, &draft.title)
                }
                None => store::create_group_item(
                    &mut tx,
                    board,
                    &draft.group_id,
                    item,
                    account.id,
                    &draft.title,
                ),
            };
            let mut saved = created.map_err(|error| match error {
                store::CreateError::InvalidGroup | store::CreateError::InvalidTitle => 422u16,
                store::CreateError::Collision => 409,
                store::CreateError::Database(e) => {
                    log::error!(
                        "create_group_item board={requested} item={} sqlstate={:?}",
                        draft.id,
                        e.code()
                    );
                    500
                }
            })?;
            if saved.created {
                created_item = Some(item.as_uuid());
                automation::apply(
                    &mut tx,
                    board,
                    item,
                    automation::Event::item_created(account.id),
                )
                .map_err(engine_error)?;
                saved.item = store::current_item(&mut tx, board, item).map_err(name_status)?;
                saved.group_id = tx
                    .query_one(
                        "SELECT group_id FROM board_items WHERE board_id=$1 AND id=$2",
                        &[&requested, &item.as_uuid()],
                    )
                    .map_err(|_| 500u16)?
                    .get(0);
            }
            group_item_body(saved)
        }
        Action::Move(item, draft) => {
            let draft = draft?;
            let actor_name = history_actor_name(&mut tx, account.id)?;
            let outcome = history::move_item(
                &mut tx,
                board,
                item,
                &draft.group_id,
                draft.expected_revision,
                account.id,
                &actor_name,
            )
            .map_err(move_status)?;
            group_item_body(outcome.item)
        }
        Action::Read if matches!((operation, shape), (SelectedRead, ReadShape::Grouped)) => {
            let (version, body) = grouped_body(&mut tx, board)?;
            revision = Some(version);
            body
        }
        Action::Read => {
            let rows = store::load_items(&mut tx, board)
                .map_err(|error| {
                    log::error!(
                        "load_items board={} sqlstate={:?}",
                        board.as_uuid(),
                        error.code()
                    );
                    500u16
                })?
                .ok_or(404u16)?;
            let items: Vec<_> = rows.into_iter().map(wire).collect();
            serde_json::to_vec(&items).expect("serializable item list")
        }
        Action::ReadName(item) => {
            let current = store::current_item(&mut tx, board, item).map_err(name_status)?;
            serde_json::to_vec(&wire(current)).expect("serializable item")
        }
        Action::Rename(item, edit) => {
            let edit = edit?;
            let actor_name = history_actor_name(&mut tx, account.id)?;
            let outcome = history::rename_item(
                &mut tx,
                board,
                item,
                edit.revision,
                &edit.title,
                account.id,
                &actor_name,
                history::RenameAutomation::Apply,
            )
            .map_err(rename_status)?;
            if outcome.changed {
                renamed = Some(item);
            }
            serde_json::to_vec(&wire(outcome.item)).expect("serializable item")
        }
    };
    if let Some(before) = structure {
        before.record(&mut tx, account.id).map_err(|_| 503u16)?;
    }
    tx.commit().map_err(|error| {
        if fold {
            log::error!(
                "set_main_table_fold commit board={requested} sqlstate={:?}",
                error.code()
            );
            // A deferred constraint or trigger can reject COMMIT. Losing the
            // connection instead gives us no reliable acknowledgment either way.
            return if error.as_db_error().is_some_and(|e| {
                e.severity() == "ERROR"
                    && !e.code().code().starts_with("08")
                    && e.code().code() != "40003"
            }) {
                500u16
            } else {
                503u16
            };
        }
        log::error!("board request commit failed board={requested}");
        500u16
    })?;
    if let Some(item) = renamed {
        events.publish_rename(db, requested, item.as_uuid());
    } else if let Some(item) = created_item {
        events.publish_board(db, ChangeKind::ItemCreated, requested, item);
    } else if board_write {
        events.publish_board(
            db,
            ChangeKind::BoardChanged,
            requested,
            changed_item.unwrap_or_default(),
        );
    }
    let hint = matches!(operation, ScopedRead)
        || ((mode == Mode::Web || revision.is_some()) && matches!(operation, SelectedRead));
    Ok((
        body,
        hint.then_some(ReadMetadata {
            can_edit,
            revision,
            owner,
        }),
    ))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    Before,
    After,
}

fn engine_error(error: automation::EngineError) -> u16 {
    match error {
        automation::EngineError::Rejected(message) => {
            log::warn!("automation rejected: {message}");
            422
        }
        automation::EngineError::Database(error) => {
            log::error!("automation execution sqlstate={:?}", error.code());
            500
        }
    }
}

fn name_status(error: SaveError) -> u16 {
    match error {
        SaveError::Rejected(RenameError::MissingItem(_)) => 404,
        SaveError::Rejected(_) => 422,
        SaveError::Conflict { .. } => 409,
        SaveError::Database(_) => 500,
    }
}

fn rename_status(error: history::RenameError) -> u16 {
    match error {
        history::RenameError::Rejected(RenameError::MissingItem(_)) => 404,
        history::RenameError::Rejected(_) => 422,
        history::RenameError::Conflict { .. } => 409,
        history::RenameError::AutomationRejected(message) => {
            log::warn!("automation rejected: {message}");
            422
        }
        history::RenameError::Database(error) => {
            log::error!("rename automation or storage sqlstate={:?}", error.code());
            500
        }
    }
}

fn move_status(error: history::MoveError) -> u16 {
    match error {
        history::MoveError::Store(store::MoveError::InvalidGroup) => 422,
        history::MoveError::Store(store::MoveError::MissingItem) => 404,
        history::MoveError::Store(store::MoveError::Conflict) => 409,
        history::MoveError::Store(store::MoveError::Database(error))
        | history::MoveError::Database(error) => {
            log::error!("move_group_item sqlstate={:?}", error.code());
            500
        }
        history::MoveError::Item(error) => name_status(error),
        history::MoveError::AutomationRejected(message) => {
            log::warn!("automation rejected: {message}");
            422
        }
    }
}

// Thirty filters may each contain one hundred 1,000-UTF-16-unit values.
// JSON control-character escaping alone can require 18,000,000 bytes, or
// 21,000,000 when the draft is carried in GraphQL's JSON-string `input`.
// Leave room for the bounded settings metadata and the operation envelope.
const MAP_SETTINGS_REQUEST_LIMIT: u64 = 32 * 1024 * 1024;

fn is_view_settings_route(method: &Method, path: &str) -> bool {
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    matches!(
        (method, parts.as_slice()),
        (Method::Post, ["navigation", "boards", _, "views", _, "map"])
            | (
                Method::Post,
                [
                    "navigation",
                    "boards",
                    _,
                    "views",
                    _,
                    "visual" | "charts" | "form-submissions"
                ]
            )
            | (
                Method::Post,
                ["navigation", "boards", _, "views", _, "kanban", "items"]
            )
            | (
                Method::Post,
                ["navigation", "boards", _, "view-facets" | "view-principals"]
            )
            | (Method::Put, ["navigation", "boards", _, "map-views"])
            | (Method::Put, ["navigation", "boards", _, "visual-views"])
            | (
                Method::Get,
                ["navigation", "boards", _, "views", "catalogue"]
            )
            | (Method::Put, ["navigation", "boards", _, "views"])
            | (
                Method::Post,
                ["navigation", "boards", _, "views", "reorder"]
            )
            | (
                Method::Post,
                [
                    "navigation",
                    "boards",
                    _,
                    "views",
                    _,
                    "duplicate" | "select"
                ]
            )
            | (Method::Delete, ["navigation", "boards", _, "views", _])
    )
}

fn view_settings_route(
    db: &mut Client,
    req: &mut dyn WireRequest,
    path: &str,
    actor: access::Actor,
    events: &realtime::Hub,
) -> ApiResult<ApiError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Duplicate {
        expected_revision: i64,
        new_id: Uuid,
        name: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Delete {
        expected_revision: i64,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Order {
        expected_board_revision: i64,
        expected_selection_revision: Option<i64>,
        ids: Vec<Uuid>,
    }
    enum Request {
        Catalog,
        Duplicate(Uuid, Duplicate),
        Delete(Uuid, Delete),
        Select(Uuid),
        Order(Order),
        Report(Uuid, views::MapQuery),
        Save(views::MapViewDraft),
        Visual(Uuid, views::VisualQuery),
        Charts(Uuid, views::VisualQuery),
        SubmitForm(Uuid, views::SubmitBoardForm, Vec<views::BoardFormUpload>),
        SaveVisual(views::VisualViewDraft),
        CreateKanban(Uuid, views::CreateKanbanItem),
        Facets(views::ViewFacetsQuery),
        Principals(Vec<String>),
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PrincipalQuery {
        #[serde(default)]
        retained_ids: Vec<String>,
    }
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    let board = parts
        .get(2)
        .and_then(|id| Uuid::parse_str(id).ok())
        .and_then(BoardId::new)
        .ok_or(404u16)?;
    // Buffer a bounded draft before taking the board's database locks.
    let request = match (req.method(), parts.as_slice()) {
        (Method::Get, ["navigation", "boards", _, "views", "catalogue"]) => Request::Catalog,
        (Method::Put, ["navigation", "boards", _, "views"]) => {
            Request::SaveVisual(read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?)
        }
        (Method::Post, ["navigation", "boards", _, "views", "reorder"]) => {
            Request::Order(read_json_limit(req, 1024 * 1024)?)
        }
        (Method::Post, ["navigation", "boards", _, "views", id, "duplicate"]) => {
            Request::Duplicate(Uuid::parse_str(id).map_err(|_| 404u16)?, read_json(req)?)
        }
        (Method::Post, ["navigation", "boards", _, "views", id, "select"]) => {
            Request::Select(Uuid::parse_str(id).map_err(|_| 404u16)?)
        }
        (Method::Delete, ["navigation", "boards", _, "views", id]) => {
            Request::Delete(Uuid::parse_str(id).map_err(|_| 404u16)?, read_json(req)?)
        }
        (Method::Post, ["navigation", "boards", _, "views", view, "form-submissions"]) => {
            let (input, uploads) = read_form_submission(req)?;
            Request::SubmitForm(Uuid::parse_str(view).map_err(|_| 404u16)?, input, uploads)
        }
        (Method::Post, ["navigation", "boards", _, "views", view, "charts"]) => Request::Charts(
            Uuid::parse_str(view).map_err(|_| 404u16)?,
            read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?,
        ),
        (Method::Post, ["navigation", "boards", _, "views", view, "visual"]) => Request::Visual(
            Uuid::parse_str(view).map_err(|_| 404u16)?,
            read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?,
        ),
        (Method::Post, ["navigation", "boards", _, "views", view, "kanban", "items"]) => {
            Request::CreateKanban(
                Uuid::parse_str(view).map_err(|_| 404u16)?,
                read_json_limit(req, 64 * 1024)?,
            )
        }
        (Method::Put, ["navigation", "boards", _, "visual-views"]) => {
            Request::SaveVisual(read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?)
        }
        (Method::Post, ["navigation", "boards", _, "views", view, "map"]) => Request::Report(
            Uuid::parse_str(view).map_err(|_| 404u16)?,
            read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?,
        ),
        (Method::Put, ["navigation", "boards", _, "map-views"]) => {
            Request::Save(read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?)
        }
        (Method::Post, ["navigation", "boards", _, "view-facets"]) => {
            Request::Facets(read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT)?)
        }
        (Method::Post, ["navigation", "boards", _, "view-principals"]) => {
            let query: PrincipalQuery = read_json_limit(req, 1024 * 1024)?;
            Request::Principals(query.retained_ids)
        }
        _ => return Err(ApiError::Status(404)),
    };
    let write = matches!(
        &request,
        Request::Duplicate(..)
            | Request::Delete(..)
            | Request::Save(_)
            | Request::SaveVisual(_)
            | Request::CreateKanban(_, _)
            | Request::SubmitForm(..)
    );
    let mut tx = db
        .build_transaction()
        .isolation_level(
            if write
                || matches!(
                    &request,
                    Request::Select(..) | Request::Order(..) | Request::Catalog
                )
            {
                postgres::IsolationLevel::ReadCommitted
            } else {
                postgres::IsolationLevel::RepeatableRead
            },
        )
        .start()
        .map_err(|_| ApiError::Status(503))?;
    let account = actor.resolve(&mut tx)?;
    access::authorize(
        &mut tx,
        &account,
        board,
        if write {
            access::Operation::SelectedWrite
        } else {
            access::Operation::SelectedRead
        },
    )
    .map_err(|status| {
        if matches!(&request, Request::SubmitForm(..)) && status == 403 {
            ApiError::FormRejected(
                403,
                "ACCESS",
                "This account needs item editing access to respond.".into(),
            )
        } else {
            ApiError::Status(status)
        }
    })?;
    let map_error = |error| match error {
        views::ViewError::Validation(code) => ApiError::ViewRejected(code),
        views::ViewError::FormInvalid(message) => {
            ApiError::FormRejected(422, "VALIDATION", message)
        }
        error => ApiError::Status(view_error(error)),
    };
    let body = match request {
        Request::Catalog=>serde_json::to_vec(&views::read_catalog(&mut tx,board,account.id).map_err(map_error)?).expect("catalogue JSON"),
        Request::Duplicate(id,input)=>serde_json::to_vec(&views::duplicate_view(&mut tx,board,account.id,id,input.expected_revision,input.new_id,&input.name).map_err(map_error)?).expect("saved view JSON"),
        Request::Delete(id,input)=>serde_json::to_vec(&views::delete_view(&mut tx,board,account.id,account.role==boardcraft_account::Role::Owner,id,input.expected_revision).map_err(map_error)?).expect("delete JSON"),
        Request::Select(id)=>serde_json::to_vec(&views::select_view(&mut tx,board,account.id,id).map_err(map_error)?).expect("catalogue JSON"),
        Request::Order(input)=>serde_json::to_vec(&views::reorder_views(&mut tx,board,account.id,input.expected_board_revision,input.expected_selection_revision,&input.ids).map_err(map_error)?).expect("catalogue JSON"),
        Request::SubmitForm(view,input,uploads)=>serde_json::to_vec(
            &views::submit_board_form(&mut tx,board,view,account.id,&input,&uploads).map_err(|error|match error {
                views::FormError::Rejected{code,message}=>ApiError::FormRejected(match code {"CONFLICT"=>409,"ACCESS"=>403,"NOT_FOUND"=>404,_=>422},code,message),
                views::FormError::Database(error)=>{
                    log::error!("form submission sqlstate={:?}",error.code());
                    if error.code().is_some_and(|code|matches!(code.code(),"23505"|"40001"|"40P01"|"55P03")) {
                        ApiError::FormRejected(409,"CONFLICT","The board changed while your response was being saved. Your answers are retained; retry.".into())
                    } else {ApiError::Status(503)}
                }
            })?
        ).expect("serializable form result"),
        Request::Charts(view, query) => serde_json::to_vec(
            &views::chart_report(&mut tx, board, account.id, view, query).map_err(map_error)?,
        )
        .expect("serializable chart report"),
        Request::Visual(view, query) => {
            let context = visual_context(&mut tx, account.id)?;
            serde_json::to_vec(
                &views::visual_report(&mut tx, board, account.id, view, query, context)
                    .map_err(map_error)?,
            )
            .expect("serializable visual report")
        }
        Request::SaveVisual(draft) => serde_json::to_vec(
            &views::save_visual_view(
                &mut tx,
                board,
                account.id,
                account.role == boardcraft_account::Role::Owner,
                draft,
            )
            .map_err(map_error)?,
        )
        .expect("serializable visual view"),
        Request::CreateKanban(view, draft) => {
            let mut saved = views::create_kanban_item(&mut tx, board, account.id, view, draft)
                .map_err(map_error)?;
            if saved.created {
                automation::apply(
                    &mut tx,
                    board,
                    saved.item.id,
                    automation::Event::item_created(account.id),
                )
                .map_err(engine_error)?;
                saved.item =
                    store::current_item(&mut tx, board, saved.item.id).map_err(name_status)?;
                saved.group_id = tx
                    .query_one(
                        "SELECT group_id FROM board_items WHERE board_id=$1 AND id=$2",
                        &[&board.as_uuid(), &saved.item.id.as_uuid()],
                    )
                    .map_err(|_| 500u16)?
                    .get(0);
            }
            group_item_body(saved)
        }
        Request::Report(view, query) => serde_json::to_vec(
            &views::map_report(&mut tx, board, account.id, view, query).map_err(map_error)?,
        )
        .expect("serializable map report"),
        Request::Save(draft) => serde_json::to_vec(
            &views::save_map(
                &mut tx,
                board,
                account.id,
                account.role == boardcraft_account::Role::Owner,
                draft,
            )
            .map_err(map_error)?,
        )
        .expect("serializable map view"),
        Request::Facets(query) => serde_json::to_vec(
            &views::view_facets(&mut tx, board, account.id, query).map_err(map_error)?,
        )
        .expect("serializable view facets"),
        Request::Principals(retained) => serde_json::to_vec(
            &views::view_principals(&mut tx, board, &retained).map_err(map_error)?,
        )
        .expect("serializable view principals"),
    };
    tx.commit().map_err(|_| ApiError::Status(503))?;
    if write {
        events.publish_board(db, ChangeKind::BoardChanged, board.as_uuid(), Uuid::nil());
    }
    Ok((body, None))
}

fn visual_context(
    db: &mut impl postgres::GenericClient,
    actor: Uuid,
) -> Result<views::VisualContext, ApiError> {
    let row=db.query_one(
        "WITH regional AS (
            SELECT COALESCE(zone.name,'Australia/Brisbane') AS time_zone,COALESCE(profile.week_start,'monday') AS week_start
            FROM (SELECT $1::uuid AS id) actor
            LEFT JOIN personal_profiles profile ON profile.account_id=actor.id
            LEFT JOIN pg_timezone_names zone ON zone.name=profile.time_zone
         ) SELECT to_char(CURRENT_TIMESTAMP AT TIME ZONE time_zone,'YYYY-MM-DD'),time_zone,week_start FROM regional",&[&actor]
    ).map_err(|_|ApiError::Status(503))?;
    Ok(views::VisualContext {
        today: row.get(0),
        time_zone: row.get(1),
        week_start: if row.get::<_, &str>(2) == "sunday" {
            views::UserWeekStart::Sunday
        } else {
            views::UserWeekStart::Monday
        },
    })
}

fn read_form_submission(
    req: &mut dyn WireRequest,
) -> Result<(views::SubmitBoardForm, Vec<views::BoardFormUpload>), ApiError> {
    let invalid = || {
        ApiError::FormRejected(
            422,
            "VALIDATION",
            "The form response could not be read. Your answers are retained; reload and retry."
                .into(),
        )
    };
    let content_type = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
        .map(|h| h.value.as_str())
        .unwrap_or("application/json")
        .to_owned();
    if content_type.starts_with("application/json") {
        return Ok((
            read_json_limit(req, MAP_SETTINGS_REQUEST_LIMIT).map_err(|_| invalid())?,
            Vec::new(),
        ));
    }
    let boundary = content_type
        .strip_prefix("multipart/form-data;")
        .and_then(|v| {
            v.split(';')
                .find_map(|part| part.trim().strip_prefix("boundary="))
        })
        .map(|v| v.trim_matches('"'))
        .filter(|v| {
            !v.is_empty() && v.len() <= 70 && v.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
        })
        .ok_or_else(invalid)?;
    let limit = 22 * 1024 * 1024;
    let body = req.read_limited(limit + 1).map_err(|_| {
        ApiError::FormRejected(
            413,
            "VALIDATION",
            "The response files exceed 20 MiB.".into(),
        )
    })?;
    if body.len() as u64 > limit {
        return Err(ApiError::FormRejected(
            413,
            "VALIDATION",
            "The response files exceed 20 MiB.".into(),
        ));
    }
    let delimiter = format!("--{boundary}");
    let marker = format!("\r\n{delimiter}");
    if !body.starts_with(delimiter.as_bytes()) {
        return Err(invalid());
    }
    let mut offset = delimiter.len();
    let mut input = None;
    let mut uploads = Vec::new();
    loop {
        if body.get(offset..offset + 2) == Some(b"--") {
            if !matches!(body.get(offset + 2..), Some(b"") | Some(b"\r\n")) {
                return Err(invalid());
            }
            break;
        }
        if body.get(offset..offset + 2) != Some(b"\r\n") {
            return Err(invalid());
        }
        offset += 2;
        let header_end = body[offset..]
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .filter(|index| *index <= 16384)
            .ok_or_else(invalid)?
            + offset;
        let headers = std::str::from_utf8(&body[offset..header_end]).map_err(|_| invalid())?;
        let disposition = headers
            .lines()
            .find_map(|line| line.strip_prefix("Content-Disposition: "))
            .filter(|line| line.starts_with("form-data;"))
            .ok_or_else(invalid)?;
        let attribute = |name: &str| multipart_attribute(disposition, name);
        let name = attribute("name").ok_or_else(invalid)?;
        let start = header_end + 4;
        let end = start
            + body[start..]
                .windows(marker.len())
                .position(|bytes| bytes == marker.as_bytes())
                .ok_or_else(invalid)?;
        if name == "input" {
            if input.is_some() || end - start > 2 * 1024 * 1024 || attribute("filename").is_some() {
                return Err(invalid());
            }
            input = Some(serde_json::from_slice(&body[start..end]).map_err(|_| invalid())?);
        } else {
            if uploads.len() >= 10 {
                return Err(invalid());
            }
            uploads.push(views::BoardFormUpload {
                id: Uuid::parse_str(&name).map_err(|_| invalid())?,
                name: attribute("filename").ok_or_else(invalid)?.to_owned(),
                content: body[start..end].to_vec(),
            });
        }
        offset = end + 2 + delimiter.len();
    }
    Ok((input.ok_or_else(invalid)?, uploads))
}

fn multipart_attribute(disposition: &str, target: &str) -> Option<String> {
    let (_, mut rest) = disposition.split_once(';')?;
    while !rest.trim().is_empty() {
        rest = rest.trim_start();
        let (key, value) = rest.split_once('=')?;
        let value = value.trim_start().strip_prefix('"')?;
        let mut text = String::new();
        let mut escaped = false;
        let mut end = None;
        for (offset, ch) in value.char_indices() {
            if escaped {
                text.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                end = Some(offset + 1);
                break;
            } else {
                text.push(ch);
            }
        }
        let tail = &value[end?..];
        if key.trim() == target {
            return Some(text);
        }
        rest = tail.trim_start().strip_prefix(';').unwrap_or("");
    }
    None
}

fn view_error(error: views::ViewError) -> u16 {
    match error {
        views::ViewError::Invalid => 422,
        views::ViewError::Validation(_) | views::ViewError::FormInvalid(_) => 422,
        views::ViewError::Conflict => 409,
        views::ViewError::Missing => 404,
        views::ViewError::Permission => 403,
        views::ViewError::Database(error) => {
            log::error!("saved view sqlstate={:?}", error.code());
            500
        }
    }
}

fn history_actor_name(tx: &mut postgres::Transaction<'_>, actor: Uuid) -> Result<String, u16> {
    Ok(tx
        .query_one("SELECT username FROM accounts WHERE id=$1", &[&actor])
        .map_err(|_| 503u16)?
        .get(0))
}

fn order_error(err: store::ReorderError, board: Uuid, op: &str) -> u16 {
    match err {
        store::ReorderError::Conflict => 409,
        store::ReorderError::Invalid => 422,
        store::ReorderError::Missing => 404,
        store::ReorderError::TooLarge => 413,
        store::ReorderError::Database(e) => {
            log::error!("{op} board={board} sqlstate={:?}", e.code());
            500
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RootDraft {
    operation_id: Uuid,
    board_revision: i64,
    item_revision: i64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionLifecycleDraft {
    operation_id: Uuid,
    board_revision: i64,
    items: Vec<SelectedRoot>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupDraft {
    board_revision: i64,
    #[serde(default)]
    move_items_to_group_id: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupOrderDraft {
    board_revision: i64,
    group_ids: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FoldDraft {
    view_revision: i64,
    group_ids: Vec<String>,
    collapsed: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EditGroupDraft {
    board_revision: i64,
    group_revision: i64,
    name: String,
    colour: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateGroupDraft {
    id: String,
    board_revision: i64,
    name: String,
    colour: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedRoot {
    id: Uuid,
    revision: i64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReorderDraft {
    operation_id: Uuid,
    group_id: String,
    anchor_id: Uuid,
    side: Side,
    board_revision: i64,
    item_revision: i64,
}

fn read_edit(req: &mut dyn WireRequest) -> Result<NameEdit, u16> {
    serde_json::from_slice(&read_body(req, 64 * 1024)?).map_err(|_| 400)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateDraft {
    id: Uuid,
    group_id: String,
    title: String,
    #[serde(default)]
    parent_item_id: Option<Uuid>,
}

fn group_item_body(saved: store::GroupItem) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"id":saved.item.id.as_uuid(),"group_id":saved.group_id,"title":saved.item.title,"revision":saved.item.revision,"parent_item_id":saved.item.parent_item_id})).unwrap()
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveDraft {
    group_id: String,
    expected_revision: i64,
}

pub(crate) fn read_json<T: serde::de::DeserializeOwned>(
    req: &mut dyn WireRequest,
) -> Result<T, u16> {
    read_json_limit(req, 64 * 1024)
}

fn read_json_limit<T: serde::de::DeserializeOwned>(
    req: &mut dyn WireRequest,
    limit: u64,
) -> Result<T, u16> {
    if web_session::one(req, "Content-Type")?.and_then(|v| v.split(';').next())
        != Some("application/json")
    {
        return Err(415);
    }
    let body = read_body(req, limit)?;
    serde_json::from_slice(&body).map_err(|_| 400)
}

fn read_body(req: &mut dyn WireRequest, limit: u64) -> Result<Vec<u8>, u16> {
    req.read_limited(limit)
}
