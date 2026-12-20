//! Pal durable turns.
//!
//! A chat owns messages; a turn is the accepted execution intent. The sweep
//! fails running turns whose worker stopped before its five-minute deadline and
//! enqueues queued turns. The turn worker claims one intent, calls the configured
//! OpenAI-compatible provider, and fences its reply against the execution id so
//! an interrupted turn cannot be completed late.
//!
//! Persistent chat, turn and message state belongs to `boardcraft_board::pal`.
//! This module keeps provider settings and transport, job coordination and the
//! server error mapping.
use postgres::Client;
use serde_json::{Value, json};
#[cfg(test)]
use std::thread;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub use boardcraft_board::pal::{PalChat, PalTurn};

pub const TURN_JOB: &str = "pal-turn";
const MAXIMUM_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub enum PalError {
    Database(postgres::Error),
    Jobs(boardcraft_jobs::Error),
    Rejected(String),
    Provider(&'static str, String),
}

impl From<postgres::Error> for PalError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

impl From<boardcraft_jobs::Error> for PalError {
    fn from(error: boardcraft_jobs::Error) -> Self {
        Self::Jobs(error)
    }
}

impl From<boardcraft_board::pal::PalError> for PalError {
    fn from(error: boardcraft_board::pal::PalError) -> Self {
        match error {
            boardcraft_board::pal::PalError::Database(error) => Self::Database(error),
            boardcraft_board::pal::PalError::Rejected(message) => Self::Rejected(message),
        }
    }
}

impl std::fmt::Display for PalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(_) => formatter.write_str("The pal store failed."),
            Self::Jobs(_) => formatter.write_str("The pal job queue failed."),
            Self::Rejected(message) => formatter.write_str(message),
            Self::Provider(code, message) => write!(formatter, "{code}: {message}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProviderConfig {
    pub url: String,
    pub token: String,
    pub model: String,
}

fn setting(key: &str) -> Option<String> {
    if let Ok(value) = std::env::var(key)
        && !value.trim().is_empty()
    {
        return Some(value.trim().to_owned());
    }
    let mut candidates = vec![PathBuf::from(".env")];
    if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2) {
        candidates.push(root.join(".env"));
    }
    for path in candidates {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            if name.trim() != key {
                continue;
            }
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .or_else(|| {
                    value
                        .strip_prefix('\'')
                        .and_then(|value| value.strip_suffix('\''))
                })
                .unwrap_or(value);
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

pub fn provider() -> Option<ProviderConfig> {
    Some(ProviderConfig {
        url: setting("PAL_PROVIDER_URL")?,
        token: setting("PAL_PROVIDER_TOKEN").unwrap_or_default(),
        model: setting("PAL_PROVIDER_MODEL").unwrap_or_else(|| "pal".into()),
    })
}

/// Accept one turn and its user message. Repeated identities return the saved
/// turn after checking that chat, owner and prompt still agree.
#[allow(clippy::too_many_arguments)]
pub fn start_turn(
    tx: &mut postgres::Transaction<'_>,
    owner: Uuid,
    chat_id: Uuid,
    turn_id: Uuid,
    title: &str,
    prompt: &str,
) -> Result<PalTurn, PalError> {
    Ok(boardcraft_board::pal::start_turn(
        tx, owner, chat_id, turn_id, title, prompt,
    )?)
}

pub fn read_turn(
    db: &mut impl postgres::GenericClient,
    owner: Uuid,
    turn_id: Uuid,
) -> Result<PalTurn, PalError> {
    Ok(boardcraft_board::pal::read_turn(db, owner, turn_id)?)
}

pub fn read_chat(
    db: &mut impl postgres::GenericClient,
    owner: Uuid,
    chat_id: Uuid,
) -> Result<PalChat, PalError> {
    Ok(boardcraft_board::pal::read_chat(db, owner, chat_id)?)
}

/// Fail turns whose worker stopped and enqueue every queued turn. The sweep is
/// durable even if the process exits after the last enqueue.
pub fn sweep(db: &mut Client) -> Result<(usize, usize), PalError> {
    let interrupted = {
        let mut tx = db.transaction()?;
        let interrupted = boardcraft_board::pal::fail_interrupted_turns(&mut tx)?;
        tx.commit()?;
        interrupted
    };
    let queued = boardcraft_board::pal::queued_turn_ids(db)?;
    let mut enqueued = 0;
    for id in queued {
        let mut tx = db.transaction()?;
        let job = boardcraft_jobs::NewJob::new(TURN_JOB)
            .idempotency_key(format!("pal-turn:{id}"))
            .payload(json!({ "turn_id": id }));
        boardcraft_jobs::enqueue(&mut tx, &job)?;
        tx.commit()?;
        enqueued += 1;
    }
    Ok((interrupted, enqueued))
}

/// Claim and execute one queued turn. Provider failures are recorded on the
/// turn; only a database failure escapes to the durable job retry.
pub fn run_turn(db: &mut Client, turn_id: Uuid) -> Result<(), PalError> {
    run_turn_with(db, turn_id, provider().as_ref())
}

fn run_turn_with(
    db: &mut Client,
    turn_id: Uuid,
    provider: Option<&ProviderConfig>,
) -> Result<(), PalError> {
    let execution = Uuid::new_v4();
    let mut tx = db.transaction()?;
    let Some(chat) = boardcraft_board::pal::claim_turn(&mut tx, turn_id, execution)? else {
        tx.commit()?;
        return Ok(());
    };
    let messages = boardcraft_board::pal::load_context(&mut tx, chat)?;
    tx.commit()?;

    let result = match provider {
        Some(provider) => call_provider(provider, &messages),
        None => Err(PalError::Provider(
            "KEY_REQUIRED",
            "Configure PAL_PROVIDER_URL and PAL_PROVIDER_TOKEN before running a pal turn.".into(),
        )),
    };
    match result {
        Ok(reply) => complete_turn(db, turn_id, execution, chat, &reply),
        Err(error) => {
            let (code, message) = match &error {
                PalError::Provider(code, message) => (*code, message.clone()),
                _ => (
                    "PROVIDER_FAILED",
                    "The pal provider could not answer this turn. The prompt is retained.".into(),
                ),
            };
            fail_turn(db, turn_id, execution, code, &message)?;
            Ok(())
        }
    }
}

fn call_provider(
    provider: &ProviderConfig,
    messages: &[boardcraft_board::pal::ContextMessage],
) -> Result<String, PalError> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build();
    let agent = ureq::Agent::new_with_config(agent);
    let body = json!({
        "model": provider.model,
        "messages": messages.iter().map(|message| {
            json!({"role": message.role, "content": message.body})
        }).collect::<Vec<_>>(),
        "stream": false,
    });
    let mut request = agent
        .post(&provider.url)
        .header("Content-Type", "application/json");
    if !provider.token.is_empty() {
        request = request.header("Authorization", format!("Bearer {}", provider.token));
    }
    let mut response = request.send_json(&body).map_err(|_| {
        PalError::Provider(
            "PROVIDER_UNAVAILABLE",
            "The pal provider could not be reached.".into(),
        )
    })?;
    let status = response.status().as_u16();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAXIMUM_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|_| {
            PalError::Provider(
                "PROVIDER_RESPONSE",
                "The pal provider response could not be read.".into(),
            )
        })?;
    if !(200..300).contains(&status) {
        return Err(PalError::Provider(
            "PROVIDER_HTTP",
            format!("The pal provider returned HTTP {status}."),
        ));
    }
    let payload: Value = serde_json::from_slice(&bytes).map_err(|_| {
        PalError::Provider(
            "PROVIDER_RESPONSE",
            "The pal provider returned invalid JSON.".into(),
        )
    })?;
    let reply = payload
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| {
            choice
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(Value::as_str)
                .or_else(|| choice.get("text").and_then(Value::as_str))
        })
        .map(str::trim)
        .filter(|reply| !reply.is_empty())
        .ok_or_else(|| {
            PalError::Provider(
                "PROVIDER_RESPONSE",
                "The pal provider returned no text.".into(),
            )
        })?;
    Ok(reply.chars().take(200_000).collect())
}

fn complete_turn(
    db: &mut Client,
    turn_id: Uuid,
    execution: Uuid,
    chat: Uuid,
    reply: &str,
) -> Result<(), PalError> {
    let mut tx = db.transaction()?;
    boardcraft_board::pal::complete_turn(&mut tx, turn_id, execution, chat, reply)?;
    tx.commit()?;
    Ok(())
}

fn fail_turn(
    db: &mut Client,
    turn_id: Uuid,
    execution: Uuid,
    code: &str,
    message: &str,
) -> Result<(), PalError> {
    let mut tx = db.transaction()?;
    boardcraft_board::pal::fail_turn(&mut tx, turn_id, execution, code, message)?;
    tx.commit()?;
    Ok(())
}

/// A bounded test provider used by the PostgreSQL checks. The production
/// worker calls the same request/response contract over HTTP.
#[cfg(test)]
fn test_provider(reply: &str) -> (String, thread::JoinHandle<()>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let body = json!({
        "choices": [{ "message": { "role": "assistant", "content": reply } }]
    })
    .to_string();
    let handle = thread::spawn(move || {
        if let Ok(Some(request)) = server.recv_timeout(Duration::from_secs(10)) {
            let response = tiny_http::Response::from_string(body);
            let _ = request.respond(response);
        }
    });
    (
        format!("http://127.0.0.1:{port}/v1/chat/completions"),
        handle,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardcraft_board::{Board, BoardId, ItemId, store};

    struct Fixture {
        config: postgres::Config,
        schema: String,
    }

    impl Fixture {
        fn new() -> Self {
            let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
                .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable test database");
            let config: postgres::Config = url.parse().unwrap();
            assert_eq!(config.get_dbname(), Some("boardcraft_test"));
            let schema = format!("pal_{}", Uuid::new_v4().simple());
            let mut db = reconnect(&config, "public");
            db.batch_execute(&format!(
                "CREATE SCHEMA {schema}; SET search_path TO {schema}"
            ))
            .unwrap();
            store::migrate(&mut db).unwrap();
            boardcraft_jobs::migrate(&mut db).unwrap();
            let mut tx = db.transaction().unwrap();
            tx.batch_execute(include_str!("../migrations/0012_pal_turns.sql"))
                .unwrap();
            tx.commit().unwrap();
            Self { config, schema }
        }

        fn client(&self) -> Client {
            reconnect(&self.config, &self.schema)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let mut db = reconnect(&self.config, "public");
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }

    fn reconnect(config: &postgres::Config, schema: &str) -> Client {
        let mut client = config.connect(postgres::NoTls).unwrap();
        client
            .batch_execute(&format!("SET search_path TO {schema}"))
            .unwrap();
        client
    }

    fn seed_chat(db: &mut Client) -> (Uuid, Uuid, Uuid) {
        let board = BoardId::new(Uuid::new_v4()).unwrap();
        let item = ItemId::new(Uuid::new_v4()).unwrap();
        let mut seed = Board::new(board);
        seed.add_item(item, "Fixture").unwrap();
        store::create_board(db, &seed).unwrap();
        (board.as_uuid(), item.as_uuid(), Uuid::new_v4())
    }

    #[test]
    fn sweep_fails_expired_running_turns_and_enqueues_queued_turns() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (_, _, owner) = seed_chat(&mut db);
        let chat = Uuid::new_v4();
        let queued = Uuid::new_v4();
        let expired = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        start_turn(&mut tx, owner, chat, queued, "Chat", "First prompt").unwrap();
        start_turn(&mut tx, owner, chat, expired, "Chat", "Expired prompt").unwrap();
        tx.commit().unwrap();
        db.execute(
            "UPDATE pal_turns SET state='running',execution_deadline=now()-interval '1 minute'
             WHERE id=$1",
            &[&expired],
        )
        .unwrap();

        let (interrupted, enqueued) = sweep(&mut db).unwrap();
        assert_eq!(interrupted, 1);
        assert_eq!(enqueued, 1);
        let row = db
            .query_one(
                "SELECT state,error_code FROM pal_turns WHERE id=$1",
                &[&expired],
            )
            .unwrap();
        assert_eq!(row.get::<_, String>(0), "failed");
        assert_eq!(row.get::<_, String>(1), "INTERRUPTED");
        assert_eq!(
            db.query_one("SELECT count(*) FROM job_queue WHERE name=$1", &[&TURN_JOB])
                .unwrap()
                .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn the_turn_worker_calls_the_provider_and_fences_the_reply() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (_, _, owner) = seed_chat(&mut db);
        let chat = Uuid::new_v4();
        let turn = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        start_turn(&mut tx, owner, chat, turn, "Chat", "Say hello").unwrap();
        tx.commit().unwrap();
        let (url, server) = test_provider("Hello from the pal provider.");
        let provider = ProviderConfig {
            url,
            token: "test".into(),
            model: "pal-test".into(),
        };
        run_turn_with(&mut db, turn, Some(&provider)).unwrap();
        server.join().unwrap();
        let state: String = db
            .query_one("SELECT state FROM pal_turns WHERE id=$1", &[&turn])
            .unwrap()
            .get(0);
        assert_eq!(state, "completed");
        let reply: String = db
            .query_one(
                "SELECT body FROM pal_messages WHERE turn_id=$1 AND role='assistant'",
                &[&turn],
            )
            .unwrap()
            .get(0);
        assert_eq!(reply, "Hello from the pal provider.");
    }

    #[test]
    fn a_reply_after_an_interruption_is_discarded() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (_, _, owner) = seed_chat(&mut db);
        let chat = Uuid::new_v4();
        let turn = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        start_turn(&mut tx, owner, chat, turn, "Chat", "Late reply").unwrap();
        tx.commit().unwrap();
        // The worker claimed with one execution id; a late completion carrying a
        // different id must not append an assistant message or change the state.
        let execution = Uuid::new_v4();
        db.execute(
            "UPDATE pal_turns SET state='running',execution_id=$2,
             execution_deadline=now()+interval '5 minutes' WHERE id=$1",
            &[&turn, &execution],
        )
        .unwrap();
        complete_turn(&mut db, turn, Uuid::new_v4(), chat, "Too late.").unwrap();
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM pal_messages WHERE turn_id=$1 AND role='assistant'",
                &[&turn]
            )
            .unwrap()
            .get::<_, i64>(0),
            0
        );
        let state: String = db
            .query_one("SELECT state FROM pal_turns WHERE id=$1", &[&turn])
            .unwrap()
            .get(0);
        assert_eq!(state, "running");
        // The owning execution can still complete normally.
        complete_turn(&mut db, turn, execution, chat, "Exactly once.").unwrap();
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM pal_messages WHERE turn_id=$1 AND role='assistant'",
                &[&turn]
            )
            .unwrap()
            .get::<_, i64>(0),
            1
        );
    }

    #[test]
    fn a_missing_provider_records_key_required() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (_, _, owner) = seed_chat(&mut db);
        let chat = Uuid::new_v4();
        let turn = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        start_turn(&mut tx, owner, chat, turn, "Chat", "No provider").unwrap();
        tx.commit().unwrap();
        run_turn_with(&mut db, turn, None).unwrap();
        let row = db
            .query_one(
                "SELECT state,error_code FROM pal_turns WHERE id=$1",
                &[&turn],
            )
            .unwrap();
        assert_eq!(row.get::<_, String>(0), "failed");
        assert_eq!(row.get::<_, String>(1), "KEY_REQUIRED");
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM pal_messages WHERE turn_id=$1",
                &[&turn]
            )
            .unwrap()
            .get::<_, i64>(0),
            1
        );
    }
}
