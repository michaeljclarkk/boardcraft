use boardcraft_board::pal::{self, ContextMessage, PalError};
use boardcraft_board::store;
use postgres::{Client, Config, NoTls};
use uuid::Uuid;

fn test_config() -> Config {
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable boardcraft test database");
    let config: Config = url.parse().expect("invalid PostgreSQL connection settings");
    assert_eq!(config.get_dbname(), Some("boardcraft_test"));
    config
}

struct Fixture {
    config: Config,
    schema: String,
}

impl Fixture {
    fn new() -> Self {
        let base = test_config();
        let schema = format!("pal_state_{}", Uuid::new_v4().simple());
        let mut public = base.connect(NoTls).unwrap();
        public
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .unwrap();
        let mut config = base;
        config.options(&format!("-c search_path={schema}"));
        let mut db = config.connect(NoTls).unwrap();
        store::migrate(&mut db).unwrap();
        db.batch_execute(include_str!(
            "../../boardcraft-server/migrations/0012_pal_turns.sql"
        ))
        .unwrap();
        Self { config, schema }
    }

    fn client(&self) -> Client {
        self.config.connect(NoTls).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(mut db) = test_config().connect(NoTls) {
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }
}

fn start(
    db: &mut Client,
    owner: Uuid,
    chat: Uuid,
    turn: Uuid,
    title: &str,
    prompt: &str,
) -> pal::PalTurn {
    let mut tx = db.transaction().unwrap();
    let turn = pal::start_turn(&mut tx, owner, chat, turn, title, prompt).unwrap();
    tx.commit().unwrap();
    turn
}

fn assert_rejected<T: std::fmt::Debug>(result: Result<T, PalError>, expected: &str) {
    match result {
        Err(PalError::Rejected(message)) => assert_eq!(message, expected),
        other => panic!("expected rejection {expected:?}, got {other:?}"),
    }
}

fn count(db: &mut Client, table: &str) -> i64 {
    db.query_one(&format!("SELECT count(*) FROM {table}"), &[])
        .unwrap()
        .get(0)
}

fn message_count(db: &mut Client, turn: Uuid) -> i64 {
    db.query_one(
        "SELECT count(*) FROM pal_messages WHERE turn_id=$1",
        &[&turn],
    )
    .unwrap()
    .get(0)
}

fn turn_state(db: &mut Client, turn: Uuid) -> (String, i32, i64) {
    let row = db
        .query_one(
            "SELECT state,attempts,revision FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    (row.get(0), row.get(1), row.get(2))
}

#[test]
fn start_turn_creates_chat_turn_and_user_message_once() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    let title = "T".repeat(205);

    let mut tx = db.transaction().unwrap();
    let created = pal::start_turn(&mut tx, owner, chat, turn, &title, "Say hello").unwrap();
    tx.commit().unwrap();
    assert_eq!(created.id, turn);
    assert_eq!(created.chat_id, chat);
    assert_eq!(created.state, "queued");
    assert_eq!(created.attempts, 0);
    assert_eq!(created.error_code, None);
    assert_eq!(created.error_message, None);
    assert_eq!(created.revision, 1);

    let stored_title: String = db
        .query_one("SELECT title FROM pal_chats WHERE id=$1", &[&chat])
        .unwrap()
        .get(0);
    assert_eq!(stored_title, "T".repeat(200));
    let message = db
        .query_one(
            "SELECT id,chat_id,turn_id,role,body FROM pal_messages WHERE turn_id=$1",
            &[&turn],
        )
        .unwrap();
    assert_ne!(message.get::<_, Uuid>(0), Uuid::nil());
    assert_eq!(message.get::<_, Uuid>(1), chat);
    assert_eq!(message.get::<_, Uuid>(2), turn);
    assert_eq!(message.get::<_, String>(3), "user");
    assert_eq!(message.get::<_, String>(4), "Say hello");
    let updated_before: String = db
        .query_one(
            "SELECT updated_at::text FROM pal_chats WHERE id=$1",
            &[&chat],
        )
        .unwrap()
        .get(0);

    // Repeating the identity with the same owner, chat and prompt returns the
    // saved turn and does not touch the chat, message or revision.
    let mut tx = db.transaction().unwrap();
    let repeated =
        pal::start_turn(&mut tx, owner, chat, turn, "Ignored title", "Say hello").unwrap();
    tx.commit().unwrap();
    assert_eq!(repeated, created);
    assert_eq!(count(&mut db, "pal_chats"), 1);
    assert_eq!(count(&mut db, "pal_turns"), 1);
    assert_eq!(message_count(&mut db, turn), 1);
    let row = db
        .query_one(
            "SELECT title,updated_at::text FROM pal_chats WHERE id=$1",
            &[&chat],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "T".repeat(200));
    assert_eq!(row.get::<_, String>(1), updated_before);

    let second = Uuid::new_v4();
    let next = start(&mut db, owner, chat, second, "Another", "Second prompt");
    assert_eq!(next.id, second);
    assert_eq!(next.state, "queued");
    assert_eq!(next.revision, 1);

    let snapshot = pal::read_chat(&mut db, owner, chat).unwrap();
    assert_eq!(snapshot.id, chat);
    assert_eq!(snapshot.title, "T".repeat(200));
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| (message.role.as_str(), message.body.as_str()))
            .collect::<Vec<_>>(),
        vec![("user", "Say hello"), ("user", "Second prompt")]
    );
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| message.turn_id)
            .collect::<Vec<_>>(),
        vec![turn, second]
    );
    assert!(
        snapshot
            .messages
            .iter()
            .all(|message| message.chat_id == chat)
    );
    assert_eq!(
        snapshot
            .turns
            .iter()
            .map(|saved| saved.id)
            .collect::<Vec<_>>(),
        vec![turn, second]
    );
    assert_eq!(snapshot.turns[0], created);
    assert_eq!(snapshot.turns[1], next);
    assert_eq!(pal::read_turn(&mut db, owner, second).unwrap(), next);
}

#[test]
fn chat_title_is_filled_once_when_it_was_empty() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();

    start(&mut db, owner, chat, Uuid::new_v4(), "", "First");
    let title = |db: &mut Client| -> String {
        db.query_one("SELECT title FROM pal_chats WHERE id=$1", &[&chat])
            .unwrap()
            .get(0)
    };
    assert_eq!(title(&mut db), "");

    start(
        &mut db,
        owner,
        chat,
        Uuid::new_v4(),
        "  Named later  ",
        "Second",
    );
    assert_eq!(title(&mut db), "  Named later  ");

    start(&mut db, owner, chat, Uuid::new_v4(), "Replacement", "Third");
    assert_eq!(title(&mut db), "  Named later  ");
}

#[test]
fn start_turn_rejects_invalid_input_and_conflicting_scopes_without_partial_writes() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let foreign = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    let prompt_error = "Start a pal turn with a chat identity and a prompt.";
    let length_error = "The pal prompt is longer than the accepted 100,000 characters.";

    let mut tx = db.transaction().unwrap();
    assert_rejected(
        pal::start_turn(&mut tx, owner, Uuid::nil(), turn, "Chat", "Prompt"),
        prompt_error,
    );
    assert_rejected(
        pal::start_turn(&mut tx, owner, chat, Uuid::nil(), "Chat", "Prompt"),
        prompt_error,
    );
    assert_rejected(
        pal::start_turn(&mut tx, owner, chat, turn, "Chat", "   "),
        prompt_error,
    );
    let too_long = "x".repeat(100_001);
    assert_rejected(
        pal::start_turn(&mut tx, owner, chat, turn, "Chat", &too_long),
        length_error,
    );
    assert_eq!(
        tx.query_one("SELECT count(*) FROM pal_chats", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    tx.rollback().unwrap();
    assert_eq!(count(&mut db, "pal_chats"), 0);
    assert_eq!(count(&mut db, "pal_turns"), 0);
    assert_eq!(count(&mut db, "pal_messages"), 0);

    let created = start(&mut db, owner, chat, turn, "Chat", "Original prompt");

    // Another owner cannot write into someone else's chat.
    let mut tx = db.transaction().unwrap();
    assert_rejected(
        pal::start_turn(&mut tx, foreign, chat, Uuid::new_v4(), "Chat", "Hijack"),
        "This chat belongs to another person.",
    );
    tx.rollback().unwrap();
    assert_eq!(count(&mut db, "pal_turns"), 1);
    assert_eq!(count(&mut db, "pal_messages"), 1);

    // Another owner cannot reuse a turn identity in a fresh chat. Rolling the
    // transaction back removes the chat the rejected request had inserted.
    let foreign_chat = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert_rejected(
        pal::start_turn(
            &mut tx,
            foreign,
            foreign_chat,
            turn,
            "Chat",
            "Original prompt",
        ),
        "This turn identity already belongs to another request.",
    );
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM pal_chats WHERE id=$1",
            &[&foreign_chat]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );

    // The owning chat cannot accept the same turn identity with a different
    // prompt or under a different chat.
    let mut tx = db.transaction().unwrap();
    assert_rejected(
        pal::start_turn(&mut tx, owner, chat, turn, "Chat", "Different prompt"),
        "This turn identity already belongs to another request.",
    );
    tx.rollback().unwrap();
    let other_chat = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert_rejected(
        pal::start_turn(&mut tx, owner, other_chat, turn, "Chat", "Original prompt"),
        "This turn identity already belongs to another request.",
    );
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one("SELECT count(*) FROM pal_chats WHERE id=$1", &[&other_chat])
            .unwrap()
            .get::<_, i64>(0),
        0
    );

    assert_eq!(count(&mut db, "pal_chats"), 1);
    assert_eq!(count(&mut db, "pal_turns"), 1);
    assert_eq!(message_count(&mut db, turn), 1);
    assert_eq!(pal::read_turn(&mut db, owner, turn).unwrap(), created);
}

#[test]
fn chat_and_turn_snapshots_are_owner_scoped() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let other = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    let created = start(&mut db, owner, chat, turn, "Chat", "Private prompt");

    let snapshot = pal::read_chat(&mut db, owner, chat).unwrap();
    assert_eq!(snapshot.title, "Chat");
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.messages[0].body, "Private prompt");
    assert_eq!(snapshot.turns, vec![created.clone()]);

    assert_rejected(
        pal::read_chat(&mut db, other, chat),
        "This pal chat is unavailable.",
    );
    assert_rejected(
        pal::read_chat(&mut db, owner, Uuid::new_v4()),
        "This pal chat is unavailable.",
    );
    assert_rejected(
        pal::read_turn(&mut db, other, turn),
        "This pal turn is unavailable.",
    );
    assert_rejected(
        pal::read_turn(&mut db, owner, Uuid::new_v4()),
        "This pal turn is unavailable.",
    );
}

#[test]
fn claim_load_context_and_completion_are_fenced_and_idempotent() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    start(&mut db, owner, chat, turn, "Chat", "Hello");

    let execution = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, execution).unwrap(),
        Some(chat)
    );
    let context = pal::load_context(&mut tx, chat).unwrap();
    tx.commit().unwrap();
    assert_eq!(context.len(), 2);
    assert_eq!(context[0].role, "system");
    assert_eq!(
        context[0].body,
        "You are Pal, the Boardcraft assistant. Answer the person's request directly and concisely."
    );
    assert_eq!(
        context[1],
        ContextMessage {
            role: "user".into(),
            body: "Hello".into(),
        }
    );

    let row = db
        .query_one(
            "SELECT state,attempts,execution_id,
                    execution_deadline > clock_timestamp() + interval '4 minutes',revision
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "running");
    assert_eq!(row.get::<_, i32>(1), 1);
    assert_eq!(row.get::<_, Option<Uuid>>(2), Some(execution));
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 2);

    // A second worker cannot claim an already running turn.
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, Uuid::new_v4()).unwrap(),
        None
    );
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("running".into(), 1, 2));

    // Stale executions cannot complete or fail this claim.
    let mut tx = db.transaction().unwrap();
    pal::complete_turn(&mut tx, turn, Uuid::new_v4(), chat, "Stale reply").unwrap();
    pal::fail_turn(&mut tx, turn, Uuid::new_v4(), "STALE", "Stale failure").unwrap();
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("running".into(), 1, 2));
    let row = db
        .query_one(
            "SELECT error_code,error_message,execution_deadline IS NULL
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, Option<String>>(0), None);
    assert_eq!(row.get::<_, Option<String>>(1), None);
    assert!(!row.get::<_, bool>(2));
    assert_eq!(message_count(&mut db, turn), 1);

    // A tool result is stored on the turn but is not offered to the provider.
    let mut tx = db.transaction().unwrap();
    let tool = pal::record_message(&mut tx, chat, turn, "tool", "Rename").unwrap();
    tx.commit().unwrap();
    let snapshot = pal::read_chat(&mut db, owner, chat).unwrap();
    assert_eq!(snapshot.messages.len(), 2);
    assert_eq!(snapshot.messages[1].id, tool);
    assert_eq!(snapshot.messages[1].role, "tool");
    assert_eq!(snapshot.messages[1].body, "Rename");
    let context = pal::load_context(&mut db, chat).unwrap();
    assert_eq!(context.len(), 2);
    assert_eq!(context[1].role, "user");

    // The owning execution completes the turn once.
    let mut tx = db.transaction().unwrap();
    pal::complete_turn(&mut tx, turn, execution, chat, "Hello back.").unwrap();
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("completed".into(), 1, 3));
    let row = db
        .query_one(
            "SELECT error_code,error_message,execution_deadline IS NULL
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, Option<String>>(0), None);
    assert_eq!(row.get::<_, Option<String>>(1), None);
    assert!(row.get::<_, bool>(2));
    let updated_before: String = db
        .query_one(
            "SELECT updated_at::text FROM pal_chats WHERE id=$1",
            &[&chat],
        )
        .unwrap()
        .get(0);

    // A repeated completion with the same execution is a no-op.
    let mut tx = db.transaction().unwrap();
    pal::complete_turn(&mut tx, turn, execution, chat, "Duplicate reply").unwrap();
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("completed".into(), 1, 3));
    let updated_after: String = db
        .query_one(
            "SELECT updated_at::text FROM pal_chats WHERE id=$1",
            &[&chat],
        )
        .unwrap()
        .get(0);
    assert_eq!(updated_after, updated_before);

    let snapshot = pal::read_chat(&mut db, owner, chat).unwrap();
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| (message.role.as_str(), message.body.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("user", "Hello"),
            ("tool", "Rename"),
            ("assistant", "Hello back."),
        ]
    );
    assert_eq!(snapshot.messages[2].turn_id, turn);
    assert_eq!(snapshot.turns.len(), 1);
    assert_eq!(snapshot.turns[0].state, "completed");
    assert_eq!(snapshot.turns[0].revision, 3);
    assert_eq!(message_count(&mut db, turn), 3);
}

#[test]
fn fail_turn_is_fenced_and_rolls_back_with_the_transaction() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    start(&mut db, owner, chat, turn, "Chat", "Fail safely");
    let execution = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, execution).unwrap(),
        Some(chat)
    );
    tx.commit().unwrap();

    // Rolled back failure keeps the turn running.
    let mut tx = db.transaction().unwrap();
    pal::fail_turn(
        &mut tx,
        turn,
        execution,
        "PROVIDER_HTTP",
        "The pal provider returned HTTP 500.",
    )
    .unwrap();
    let row = tx
        .query_one(
            "SELECT state,error_code,error_message,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "failed");
    assert_eq!(
        row.get::<_, Option<String>>(1).as_deref(),
        Some("PROVIDER_HTTP")
    );
    assert_eq!(
        row.get::<_, Option<String>>(2).as_deref(),
        Some("The pal provider returned HTTP 500.")
    );
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 3);
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT state,error_code,error_message,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "running");
    assert_eq!(row.get::<_, Option<String>>(1), None);
    assert_eq!(row.get::<_, Option<String>>(2), None);
    assert!(!row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 2);

    // A stale execution cannot fail the turn.
    let mut tx = db.transaction().unwrap();
    pal::fail_turn(&mut tx, turn, Uuid::new_v4(), "STALE", "Stale failure").unwrap();
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("running".into(), 1, 2));

    let mut tx = db.transaction().unwrap();
    pal::fail_turn(
        &mut tx,
        turn,
        execution,
        "KEY_REQUIRED",
        "Configure a provider before running this turn.",
    )
    .unwrap();
    tx.commit().unwrap();
    let row = db
        .query_one(
            "SELECT state,error_code,error_message,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "failed");
    assert_eq!(
        row.get::<_, Option<String>>(1).as_deref(),
        Some("KEY_REQUIRED")
    );
    assert_eq!(
        row.get::<_, Option<String>>(2).as_deref(),
        Some("Configure a provider before running this turn.")
    );
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 3);

    // A repeated failure changes nothing.
    let mut tx = db.transaction().unwrap();
    pal::fail_turn(&mut tx, turn, execution, "OTHER", "Other failure").unwrap();
    tx.commit().unwrap();
    let row = db
        .query_one(
            "SELECT error_code,error_message,revision FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(
        row.get::<_, Option<String>>(0).as_deref(),
        Some("KEY_REQUIRED")
    );
    assert_eq!(
        row.get::<_, Option<String>>(1).as_deref(),
        Some("Configure a provider before running this turn.")
    );
    assert_eq!(row.get::<_, i64>(2), 3);
}

#[test]
fn caller_transactions_roll_back_chat_turn_claim_message_and_completion_writes() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();

    let mut tx = db.transaction().unwrap();
    pal::start_turn(&mut tx, owner, chat, turn, "Chat", "Rollback").unwrap();
    assert_eq!(
        tx.query_one("SELECT count(*) FROM pal_turns", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
    tx.rollback().unwrap();
    assert_eq!(count(&mut db, "pal_chats"), 0);
    assert_eq!(count(&mut db, "pal_turns"), 0);
    assert_eq!(count(&mut db, "pal_messages"), 0);

    start(&mut db, owner, chat, turn, "Chat", "Rollback");

    // A rolled back claim leaves the turn queued.
    let execution = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, execution).unwrap(),
        Some(chat)
    );
    assert_eq!(pal::load_context(&mut tx, chat).unwrap().len(), 2);
    tx.rollback().unwrap();
    let row = db
        .query_one(
            "SELECT state,attempts,execution_id IS NULL,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&turn],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "queued");
    assert_eq!(row.get::<_, i32>(1), 0);
    assert!(row.get::<_, bool>(2));
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 1);

    // A rolled back tool message, reply and chat touch leave no trace.
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, execution).unwrap(),
        Some(chat)
    );
    tx.commit().unwrap();
    let updated_before: String = db
        .query_one(
            "SELECT updated_at::text FROM pal_chats WHERE id=$1",
            &[&chat],
        )
        .unwrap()
        .get(0);
    let mut tx = db.transaction().unwrap();
    pal::record_message(&mut tx, chat, turn, "tool", "Rolled back tool").unwrap();
    pal::complete_turn(&mut tx, turn, execution, chat, "Rolled back reply").unwrap();
    tx.rollback().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("running".into(), 1, 2));
    assert_eq!(message_count(&mut db, turn), 1);
    let updated_after: String = db
        .query_one(
            "SELECT updated_at::text FROM pal_chats WHERE id=$1",
            &[&chat],
        )
        .unwrap()
        .get(0);
    assert_eq!(updated_after, updated_before);

    // The committed completion appends exactly one reply.
    let mut tx = db.transaction().unwrap();
    pal::complete_turn(&mut tx, turn, execution, chat, "Committed reply").unwrap();
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("completed".into(), 1, 3));
    let snapshot = pal::read_chat(&mut db, owner, chat).unwrap();
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| (message.role.as_str(), message.body.as_str()))
            .collect::<Vec<_>>(),
        vec![("user", "Rollback"), ("assistant", "Committed reply")]
    );

    let mut tx = db.transaction().unwrap();
    assert_eq!(
        pal::claim_turn(&mut tx, turn, Uuid::new_v4()).unwrap(),
        None
    );
    tx.commit().unwrap();
    assert_eq!(turn_state(&mut db, turn), ("completed".into(), 1, 3));
}

#[test]
fn interrupted_sweep_fails_expired_turns_and_lists_queued_turns_in_order() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let queued_first = Uuid::new_v4();
    let queued_second = Uuid::new_v4();
    let expired = Uuid::new_v4();
    let active = Uuid::new_v4();
    let completed = Uuid::new_v4();
    for (turn, prompt) in [
        (queued_first, "Queued first"),
        (queued_second, "Queued second"),
        (expired, "Expired"),
        (active, "Still running"),
        (completed, "Completed"),
    ] {
        start(&mut db, owner, chat, turn, "Chat", prompt);
    }
    let expired_execution = Uuid::new_v4();
    db.execute(
        "UPDATE pal_turns
         SET state='running',attempts=1,execution_id=$2,
             execution_deadline=now()-interval '1 minute',revision=2
         WHERE id=$1",
        &[&expired, &expired_execution],
    )
    .unwrap();
    let active_execution = Uuid::new_v4();
    db.execute(
        "UPDATE pal_turns
         SET state='running',attempts=1,execution_id=$2,
             execution_deadline=now()+interval '5 minutes',revision=2
         WHERE id=$1",
        &[&active, &active_execution],
    )
    .unwrap();
    db.execute(
        "UPDATE pal_turns SET state='completed',revision=2 WHERE id=$1",
        &[&completed],
    )
    .unwrap();

    // A rolled back sweep leaves the expired turn running.
    let mut tx = db.transaction().unwrap();
    assert_eq!(pal::fail_interrupted_turns(&mut tx).unwrap(), 1);
    let row = tx
        .query_one(
            "SELECT state,error_code FROM pal_turns WHERE id=$1",
            &[&expired],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "failed");
    assert_eq!(row.get::<_, String>(1), "INTERRUPTED");
    tx.rollback().unwrap();
    assert_eq!(turn_state(&mut db, expired).0, "running");

    let mut tx = db.transaction().unwrap();
    assert_eq!(pal::fail_interrupted_turns(&mut tx).unwrap(), 1);
    tx.commit().unwrap();
    let row = db
        .query_one(
            "SELECT state,error_code,error_message,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&expired],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "failed");
    assert_eq!(row.get::<_, String>(1), "INTERRUPTED");
    assert_eq!(
        row.get::<_, String>(2),
        "The worker stopped before this turn completed. Partial text and accepted actions are retained; review them before resending."
    );
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 3);

    let row = db
        .query_one(
            "SELECT state,error_code,error_message,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&active],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "running");
    assert_eq!(row.get::<_, Option<String>>(1), None);
    assert_eq!(row.get::<_, Option<String>>(2), None);
    assert!(!row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 2);

    let row = db
        .query_one(
            "SELECT state,error_code,error_message,execution_deadline IS NULL,revision
             FROM pal_turns WHERE id=$1",
            &[&completed],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "completed");
    assert_eq!(row.get::<_, Option<String>>(1), None);
    assert_eq!(row.get::<_, Option<String>>(2), None);
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, i64>(4), 2);

    assert_eq!(
        pal::queued_turn_ids(&mut db).unwrap(),
        vec![queued_first, queued_second]
    );

    // The sweep state transition already committed, so a later sweep has
    // nothing more to interrupt but still lists the waiting queue.
    let mut tx = db.transaction().unwrap();
    assert_eq!(pal::fail_interrupted_turns(&mut tx).unwrap(), 0);
    tx.commit().unwrap();
    assert_eq!(
        pal::queued_turn_ids(&mut db).unwrap(),
        vec![queued_first, queued_second]
    );
}

#[test]
fn load_context_orders_supported_messages_and_skips_tool_results() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    start(&mut db, owner, chat, turn, "Chat", "First");

    let mut tx = db.transaction().unwrap();
    let second = pal::record_message(&mut tx, chat, turn, "assistant", "Second").unwrap();
    let tool = pal::record_message(&mut tx, chat, turn, "tool", "Ignored").unwrap();
    let third = pal::record_message(&mut tx, chat, turn, "user", "Third").unwrap();
    tx.commit().unwrap();
    let first: Uuid = db
        .query_one("SELECT id FROM pal_messages WHERE body='First'", &[])
        .unwrap()
        .get(0);
    for (index, id) in [first, second, tool, third].into_iter().enumerate() {
        let seconds = (index + 1) as f64;
        db.execute(
            "UPDATE pal_messages
             SET created_at=make_timestamp(2026,1,1,0,0,0)
                 + make_interval(secs => $2::double precision)
             WHERE id=$1",
            &[&id, &seconds],
        )
        .unwrap();
    }

    let context = pal::load_context(&mut db, chat).unwrap();
    assert_eq!(
        context
            .iter()
            .map(|message| (message.role.as_str(), message.body.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                "system",
                "You are Pal, the Boardcraft assistant. Answer the person's request directly and concisely."
            ),
            ("user", "First"),
            ("assistant", "Second"),
            ("user", "Third"),
        ]
    );

    // The stored snapshot still contains the tool result in message order.
    let snapshot = pal::read_chat(&mut db, owner, chat).unwrap();
    assert_eq!(
        snapshot
            .messages
            .iter()
            .map(|message| message.body.as_str())
            .collect::<Vec<_>>(),
        vec!["First", "Second", "Ignored", "Third"]
    );
    assert_eq!(snapshot.messages[2].role, "tool");
}

#[test]
fn load_context_keeps_only_the_newest_messages_within_its_budgets() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let owner = Uuid::new_v4();

    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    start(&mut db, owner, chat, turn, "Chat", "Seed");
    let mut tx = db.transaction().unwrap();
    for index in 0..60 {
        pal::record_message(&mut tx, chat, turn, "user", &format!("limit-{index:02}")).unwrap();
    }
    tx.commit().unwrap();
    db.execute(
        "UPDATE pal_messages
         SET created_at=make_timestamp(2026,1,1,0,0,0) - interval '1 second'
         WHERE chat_id=$1 AND body='Seed'",
        &[&chat],
    )
    .unwrap();
    let rows = db
        .query(
            "SELECT id FROM pal_messages
             WHERE chat_id=$1 AND body LIKE 'limit-%' ORDER BY body",
            &[&chat],
        )
        .unwrap();
    for (index, row) in rows.iter().enumerate() {
        let id: Uuid = row.get(0);
        let seconds = (index + 1) as f64;
        db.execute(
            "UPDATE pal_messages
             SET created_at=make_timestamp(2026,1,1,0,0,0)
                 + make_interval(secs => $2::double precision)
             WHERE id=$1",
            &[&id, &seconds],
        )
        .unwrap();
    }
    let context = pal::load_context(&mut db, chat).unwrap();
    assert_eq!(context.len(), 51);
    assert_eq!(context[0].role, "system");
    let bodies: Vec<&str> = context[1..]
        .iter()
        .map(|message| message.body.as_str())
        .collect();
    let expected: Vec<String> = (10..60).map(|index| format!("limit-{index:02}")).collect();
    assert_eq!(
        bodies,
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );

    // The byte budget drops older messages once the newest ones exceed it.
    let chat = Uuid::new_v4();
    let turn = Uuid::new_v4();
    let older = "a".repeat(60_000);
    let newer = "b".repeat(60_000);
    start(&mut db, owner, chat, turn, "Chat", &older);
    let mut tx = db.transaction().unwrap();
    let recent = pal::record_message(&mut tx, chat, turn, "assistant", &newer).unwrap();
    tx.commit().unwrap();
    db.execute(
        "UPDATE pal_messages
         SET created_at=make_timestamp(2026,1,1,0,0,0) - interval '1 second'
         WHERE chat_id=$1 AND role='user'",
        &[&chat],
    )
    .unwrap();
    db.execute(
        "UPDATE pal_messages
         SET created_at=make_timestamp(2026,1,1,0,0,0)
         WHERE id=$1",
        &[&recent],
    )
    .unwrap();
    let context = pal::load_context(&mut db, chat).unwrap();
    assert_eq!(context.len(), 2);
    assert_eq!(context[0].role, "system");
    assert_eq!(context[1].role, "assistant");
    assert_eq!(context[1].body, newer);
}
