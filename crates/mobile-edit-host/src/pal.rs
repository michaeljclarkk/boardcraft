//! Pal (the owner's renamed Sidekick) durable turns.
//!
//! A chat owns messages; a turn is the accepted execution intent. The sweep
//! fails running turns whose worker stopped before its five-minute deadline and
//! enqueues queued turns. The turn worker claims one intent, calls the configured
//! OpenAI-compatible provider, and fences its reply against the execution id so
//! an interrupted turn cannot be completed late.
use postgres::{Client, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(test)]
use std::thread;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub const TURN_JOB: &str = "pal-turn";
const MAXIMUM_CONTEXT_CHARACTERS: usize = 100_000;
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PalMessage {
    pub id: Uuid,
    pub chat_id: Uuid,
    pub turn_id: Uuid,
    pub role: String,
    pub body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PalTurn {
    pub id: Uuid,
    pub chat_id: Uuid,
    pub state: String,
    pub attempts: i32,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub revision: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PalChat {
    pub id: Uuid,
    pub title: String,
    pub messages: Vec<PalMessage>,
    pub turns: Vec<PalTurn>,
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

const TURN_FIELDS: &str = "id,chat_id,state,attempts,error_code,error_message,revision";

fn turn_record(row: &postgres::Row) -> PalTurn {
    PalTurn {
        id: row.get(0),
        chat_id: row.get(1),
        state: row.get(2),
        attempts: row.get(3),
        error_code: row.get(4),
        error_message: row.get(5),
        revision: row.get(6),
    }
}

/// Accept one turn and its user message. Repeated identities return the saved
/// turn after checking that chat, owner and prompt still agree.
#[allow(clippy::too_many_arguments)]
pub fn start_turn(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    chat_id: Uuid,
    turn_id: Uuid,
    title: &str,
    prompt: &str,
) -> Result<PalTurn, PalError> {
    if chat_id.is_nil() || turn_id.is_nil() || prompt.trim().is_empty() {
        return Err(PalError::Rejected(
            "Start a pal turn with a chat identity and a prompt.".into(),
        ));
    }
    if prompt.encode_utf16().count() > 100_000 {
        return Err(PalError::Rejected(
            "The pal prompt is longer than the accepted 100,000 characters.".into(),
        ));
    }
    let existing = tx.query_opt(
        "SELECT owner_id FROM pal_chats WHERE id=$1 FOR UPDATE",
        &[&chat_id],
    )?;
    match existing {
        Some(row) if row.get::<_, Uuid>(0) != owner => {
            return Err(PalError::Rejected(
                "This chat belongs to another person.".into(),
            ));
        }
        Some(_) => {
            if !title.trim().is_empty() {
                tx.execute(
                    "UPDATE pal_chats SET title=$2,updated_at=clock_timestamp()
                     WHERE id=$1 AND title=''",
                    &[&chat_id, &title.chars().take(200).collect::<String>()],
                )?;
            }
        }
        None => {
            tx.execute(
                "INSERT INTO pal_chats(id,owner_id,title) VALUES($1,$2,$3)",
                &[
                    &chat_id,
                    &owner,
                    &title.chars().take(200).collect::<String>(),
                ],
            )?;
        }
    }
    if let Some(row) = tx.query_opt(
        "SELECT id,chat_id,state,attempts,error_code,error_message,revision
         FROM pal_turns WHERE id=$1 FOR UPDATE",
        &[&turn_id],
    )? {
        let turn = turn_record(&row);
        let saved = tx.query_one(
            "SELECT owner_id,prompt FROM pal_turns WHERE id=$1",
            &[&turn_id],
        )?;
        let saved: (Uuid, String) = (saved.get(0), saved.get(1));
        if saved.0 != owner || turn.chat_id != chat_id || saved.1 != prompt {
            return Err(PalError::Rejected(
                "This turn identity already belongs to another request.".into(),
            ));
        }
        return Ok(turn);
    }
    tx.execute(
        "INSERT INTO pal_turns(id,chat_id,owner_id,prompt) VALUES($1,$2,$3,$4)",
        &[&turn_id, &chat_id, &owner, &prompt],
    )?;
    tx.execute(
        "INSERT INTO pal_messages(id,chat_id,turn_id,role,body)
         VALUES($1,$2,$3,'user',$4)",
        &[&Uuid::new_v4(), &chat_id, &turn_id, &prompt],
    )?;
    tx.execute(
        "UPDATE pal_chats SET updated_at=clock_timestamp() WHERE id=$1",
        &[&chat_id],
    )?;
    let row = tx.query_one(
        &format!("SELECT {TURN_FIELDS} FROM pal_turns WHERE id=$1"),
        &[&turn_id],
    )?;
    Ok(turn_record(&row))
}

pub fn read_turn(
    db: &mut impl postgres::GenericClient,
    owner: Uuid,
    turn_id: Uuid,
) -> Result<PalTurn, PalError> {
    db.query_opt(
        &format!("SELECT {TURN_FIELDS} FROM pal_turns WHERE id=$1 AND owner_id=$2"),
        &[&turn_id, &owner],
    )?
    .as_ref()
    .map(turn_record)
    .ok_or_else(|| PalError::Rejected("This pal turn is unavailable.".into()))
}

pub fn read_chat(
    db: &mut impl postgres::GenericClient,
    owner: Uuid,
    chat_id: Uuid,
) -> Result<PalChat, PalError> {
    let chat = db
        .query_opt(
            "SELECT id,title FROM pal_chats WHERE id=$1 AND owner_id=$2",
            &[&chat_id, &owner],
        )?
        .ok_or_else(|| PalError::Rejected("This pal chat is unavailable.".into()))?;
    let messages = db
        .query(
            "SELECT id,chat_id,turn_id,role,body FROM pal_messages
             WHERE chat_id=$1 ORDER BY created_at,id LIMIT 500",
            &[&chat_id],
        )?
        .into_iter()
        .map(|row| PalMessage {
            id: row.get(0),
            chat_id: row.get(1),
            turn_id: row.get(2),
            role: row.get(3),
            body: row.get(4),
        })
        .collect();
    let turns = db
        .query(
            &format!(
                "SELECT {TURN_FIELDS} FROM pal_turns WHERE chat_id=$1
                 ORDER BY created_at,id LIMIT 200"
            ),
            &[&chat_id],
        )?
        .iter()
        .map(turn_record)
        .collect();
    Ok(PalChat {
        id: chat.get(0),
        title: chat.get(1),
        messages,
        turns,
    })
}

/// Fail turns whose worker stopped and enqueue every queued turn. The sweep is
/// durable even if the process exits after the last enqueue.
pub fn sweep(db: &mut Client) -> Result<(usize, usize), PalError> {
    let interrupted = db.execute(
        "UPDATE pal_turns
         SET state='failed',error_code='INTERRUPTED',
             error_message='The worker stopped before this turn completed. Partial text and accepted actions are retained; review them before resending.',
             execution_deadline=NULL,revision=revision+1,updated_at=clock_timestamp()
         WHERE state='running' AND execution_deadline < clock_timestamp()",
        &[],
    )?;
    let queued: Vec<Uuid> = db
        .query(
            "SELECT id FROM pal_turns WHERE state='queued'
             ORDER BY created_at,id LIMIT 50",
            &[],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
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
    Ok((interrupted as usize, enqueued))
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
    let row = tx.query_opt(
        "UPDATE pal_turns
         SET state='running',attempts=attempts+1,execution_id=$2,
             execution_deadline=clock_timestamp()+interval '5 minutes',
             revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state='queued'
         RETURNING chat_id,owner_id",
        &[&turn_id, &execution],
    )?;
    let Some(row) = row else {
        tx.commit()?;
        return Ok(());
    };
    let chat: Uuid = row.get(0);
    let _owner: Uuid = row.get(1);
    let messages = load_context(&mut tx, chat)?;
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

fn load_context(tx: &mut Transaction<'_>, chat: Uuid) -> Result<Vec<(String, String)>, PalError> {
    let rows = tx.query(
        "SELECT role,body FROM pal_messages WHERE chat_id=$1
         ORDER BY created_at,id LIMIT 200",
        &[&chat],
    )?;
    let mut messages = vec![(
        "system".to_owned(),
        "You are Pal, the boardcraft assistant. Answer the person's request directly and concisely."
            .to_owned(),
    )];
    let mut characters = messages[0].1.len();
    let mut pending = Vec::new();
    for row in rows.into_iter().rev() {
        let role: String = row.get(0);
        let body: String = row.get(1);
        if !matches!(role.as_str(), "user" | "assistant" | "system") {
            continue;
        }
        characters += body.len();
        if characters > MAXIMUM_CONTEXT_CHARACTERS || pending.len() >= 50 {
            break;
        }
        pending.push((role, body));
    }
    pending.reverse();
    messages.extend(pending);
    Ok(messages)
}

fn call_provider(
    provider: &ProviderConfig,
    messages: &[(String, String)],
) -> Result<String, PalError> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build();
    let agent = ureq::Agent::new_with_config(agent);
    let body = json!({
        "model": provider.model,
        "messages": messages.iter().map(|(role, content)| {
            json!({"role": role, "content": content})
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
    let updated = tx.execute(
        "UPDATE pal_turns
         SET state='completed',error_code=NULL,error_message=NULL,
             execution_deadline=NULL,revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state='running' AND execution_id=$2",
        &[&turn_id, &execution],
    )?;
    if updated > 0 {
        tx.execute(
            "INSERT INTO pal_messages(id,chat_id,turn_id,role,body)
             VALUES($1,$2,$3,'assistant',$4)",
            &[&Uuid::new_v4(), &chat, &turn_id, &reply],
        )?;
        tx.execute(
            "UPDATE pal_chats SET updated_at=clock_timestamp() WHERE id=$1",
            &[&chat],
        )?;
    }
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
    db.execute(
        "UPDATE pal_turns
         SET state='failed',error_code=$3,error_message=$4,
             execution_deadline=NULL,revision=revision+1,updated_at=clock_timestamp()
         WHERE id=$1 AND state='running' AND execution_id=$2",
        &[&turn_id, &execution, &code, &message],
    )?;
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
            let url = std::env::var("RUSTDAY_TEST_DATABASE_URL")
                .expect("RUSTDAY_TEST_DATABASE_URL must name a disposable test database");
            let config: postgres::Config = url.parse().unwrap();
            assert_eq!(config.get_dbname(), Some("rustday_test"));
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
