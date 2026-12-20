use boardcraft_board::notifications::{
    self, Delivery, DeliveryIntent, NotificationError, RetryOutcome,
};
use boardcraft_board::{Board, BoardId, store};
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
    board: BoardId,
    item: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let base = test_config();
        let schema = format!("notification_delivery_{}", Uuid::new_v4().simple());
        let mut public = base.connect(NoTls).unwrap();
        public
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .unwrap();
        let mut config = base;
        config.options(&format!("-c search_path={schema}"));
        let mut db = config.connect(NoTls).unwrap();
        store::migrate(&mut db).unwrap();
        db.batch_execute(include_str!(
            "../../boardcraft-server/migrations/0010_notification_deliveries.sql"
        ))
        .unwrap();
        db.batch_execute(
            "ALTER TABLE notification_deliveries
             ADD COLUMN manual_retries integer NOT NULL DEFAULT 0",
        )
        .unwrap();
        let board = BoardId::new(Uuid::new_v4()).unwrap();
        store::create_board(&mut db, &Board::new(board)).unwrap();
        Self {
            config,
            schema,
            board,
            item: Uuid::new_v4(),
        }
    }

    fn client(&self) -> Client {
        self.config.connect(NoTls).unwrap()
    }

    fn intent(&self, recipient: Uuid, key: &str) -> DeliveryIntent {
        DeliveryIntent {
            board_id: self.board.as_uuid(),
            item_id: self.item,
            automation_id: None,
            recipient_id: recipient,
            actor_id: None,
            kind: "automation",
            title: "Automation notification".into(),
            message: "Ink was renamed".into(),
            idempotency_key: key.into(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let base = test_config();
        if let Ok(mut db) = base.connect(NoTls) {
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }
}

fn enqueue(db: &mut Client, fixture: &Fixture, recipient: Uuid, key: &str) -> Uuid {
    let mut tx = db.transaction().unwrap();
    let id = notifications::enqueue_delivery(&mut tx, &fixture.intent(recipient, key)).unwrap();
    tx.commit().unwrap();
    id
}

fn delivery_for(fixture: &Fixture, id: Uuid, recipient: Uuid) -> Delivery {
    Delivery {
        id,
        board_id: fixture.board.as_uuid(),
        item_id: fixture.item,
        automation_id: None,
        recipient_id: recipient,
        actor_id: None,
        kind: "automation".into(),
        title: "Automation notification".into(),
        message: "Ink was renamed".into(),
        attempts: 0,
        automatic_attempts: 0,
        revision: 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn seed_delivery_and_inbox(
    db: &mut Client,
    fixture: &Fixture,
    id: Uuid,
    recipient: Uuid,
    delivery_email_status: &str,
    inbox_email_status: Option<&str>,
    age_minutes: i32,
) {
    let board = fixture.board.as_uuid();
    let item = fixture.item;
    let key = format!("delivery:{id}");
    db.execute(
        "INSERT INTO notification_deliveries(
             id,board_id,item_id,recipient_id,kind,title,message,idempotency_key,
             state,email_status,delivered_at)
         VALUES($1,$2,$3,$4,'automation','Title','Message',$5,'delivered',$6,
                now() - make_interval(mins => $7::int))",
        &[
            &id,
            &board,
            &item,
            &recipient,
            &key,
            &delivery_email_status,
            &age_minutes,
        ],
    )
    .unwrap();
    if let Some(status) = inbox_email_status {
        db.execute(
            "INSERT INTO inbox_notifications(
                 id,board_id,item_id,recipient_id,kind,title,message,delivery_id,email_status)
             VALUES($1,$2,$3,$4,'automation','Title','Message',$1,$5)",
            &[&id, &board, &item, &recipient, &status],
        )
        .unwrap();
    }
}

fn email_statuses(db: &mut Client, id: Uuid) -> (String, Option<String>) {
    let row = db
        .query_one(
            "SELECT d.email_status,i.email_status
             FROM notification_deliveries d
             LEFT JOIN inbox_notifications i ON i.delivery_id=d.id
             WHERE d.id=$1",
            &[&id],
        )
        .unwrap();
    (row.get(0), row.get(1))
}

#[test]
fn interrupted_email_reset_updates_both_tables_atomically_and_rolls_back() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let recipient = Uuid::new_v4();
    let old = Uuid::new_v4();
    let recent = Uuid::new_v4();
    let submitted = Uuid::new_v4();
    let orphan = Uuid::new_v4();
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        old,
        recipient,
        "submitting",
        Some("submitting"),
        11,
    );
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        recent,
        recipient,
        "submitting",
        Some("submitting"),
        0,
    );
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        submitted,
        recipient,
        "submitted",
        Some("submitted"),
        11,
    );
    seed_delivery_and_inbox(&mut db, &fixture, orphan, recipient, "submitting", None, 11);

    let mut tx = db.transaction().unwrap();
    notifications::reset_interrupted_email_statuses(&mut tx).unwrap();
    tx.rollback().unwrap();
    assert_eq!(
        email_statuses(&mut db, old),
        ("submitting".into(), Some("submitting".into()))
    );

    let mut tx = db.transaction().unwrap();
    notifications::reset_interrupted_email_statuses(&mut tx).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        email_statuses(&mut db, old),
        ("unconfirmed".into(), Some("unconfirmed".into()))
    );
    assert_eq!(
        email_statuses(&mut db, recent),
        ("submitting".into(), Some("submitting".into()))
    );
    assert_eq!(
        email_statuses(&mut db, submitted),
        ("submitted".into(), Some("submitted".into()))
    );
    assert_eq!(
        email_statuses(&mut db, orphan),
        ("unconfirmed".into(), None)
    );

    // A failure in the inbox update must also roll back the delivery update.
    db.execute(
        "UPDATE notification_deliveries
         SET email_status='submitting', delivered_at=now() - interval '11 minutes'
         WHERE id=$1",
        &[&old],
    )
    .unwrap();
    db.execute(
        "UPDATE inbox_notifications SET email_status='submitting' WHERE delivery_id=$1",
        &[&old],
    )
    .unwrap();
    db.execute(
        "UPDATE notification_deliveries
         SET email_status='submitting', delivered_at=now() - interval '11 minutes'
         WHERE id=$1",
        &[&orphan],
    )
    .unwrap();
    db.batch_execute(
        "ALTER TABLE inbox_notifications
         ADD CONSTRAINT reject_unconfirmed CHECK (email_status <> 'unconfirmed') NOT VALID",
    )
    .unwrap();
    assert!(notifications::reset_interrupted_email_statuses(&mut db).is_err());
    assert_eq!(
        email_statuses(&mut db, old),
        ("submitting".into(), Some("submitting".into()))
    );
    assert_eq!(email_statuses(&mut db, orphan), ("submitting".into(), None));
    db.batch_execute("ALTER TABLE inbox_notifications DROP CONSTRAINT reject_unconfirmed")
        .unwrap();
}

#[test]
fn relay_email_status_changes_only_while_both_rows_are_submitting() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let recipient = Uuid::new_v4();
    let active = Uuid::new_v4();
    let mismatched = Uuid::new_v4();
    let stale = Uuid::new_v4();
    let rolled_back = Uuid::new_v4();
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        active,
        recipient,
        "submitting",
        Some("submitting"),
        0,
    );
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        mismatched,
        recipient,
        "submitting",
        Some("not_requested"),
        0,
    );
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        stale,
        recipient,
        "unconfirmed",
        Some("submitting"),
        0,
    );
    seed_delivery_and_inbox(
        &mut db,
        &fixture,
        rolled_back,
        recipient,
        "submitting",
        Some("submitting"),
        0,
    );

    notifications::record_relay_email_status(&mut db, active, "submitted").unwrap();
    assert_eq!(
        email_statuses(&mut db, active),
        ("submitted".into(), Some("submitted".into()))
    );
    notifications::record_relay_email_status(&mut db, active, "unconfirmed").unwrap();
    assert_eq!(
        email_statuses(&mut db, active),
        ("submitted".into(), Some("submitted".into()))
    );

    notifications::record_relay_email_status(&mut db, mismatched, "unconfirmed").unwrap();
    assert_eq!(
        email_statuses(&mut db, mismatched),
        ("unconfirmed".into(), Some("not_requested".into()))
    );
    notifications::record_relay_email_status(&mut db, stale, "submitted").unwrap();
    assert_eq!(
        email_statuses(&mut db, stale),
        ("unconfirmed".into(), Some("submitting".into()))
    );

    let mut tx = db.transaction().unwrap();
    notifications::record_relay_email_status(&mut tx, rolled_back, "submitted").unwrap();
    tx.rollback().unwrap();
    assert_eq!(
        email_statuses(&mut db, rolled_back),
        ("submitting".into(), Some("submitting".into()))
    );

    notifications::record_relay_email_status(&mut db, Uuid::new_v4(), "submitted").unwrap();
}

type RetryRow = (String, Option<String>, i32, i32, i32, i32, bool, bool);

fn retry_row(db: &mut Client, id: Uuid) -> RetryRow {
    let row = db
        .query_one(
            "SELECT state,error,attempts,automatic_attempts,manual_retries,revision,
                    next_attempt_at IS NOT NULL,next_attempt_at <= now()
             FROM notification_deliveries WHERE id=$1",
            &[&id],
        )
        .unwrap();
    (
        row.get(0),
        row.get(1),
        row.get(2),
        row.get(3),
        row.get(4),
        row.get(5),
        row.get(6),
        row.get(7),
    )
}

fn seed_retry_delivery(db: &mut Client, fixture: &Fixture, id: Uuid, state: &str) {
    let board = fixture.board.as_uuid();
    let item = fixture.item;
    let recipient = Uuid::new_v4();
    let key = format!("delivery:{id}");
    db.execute(
        "INSERT INTO notification_deliveries(
             id,board_id,item_id,recipient_id,kind,title,message,idempotency_key,
             state,attempts,automatic_attempts,manual_retries,revision,error,next_attempt_at)
         VALUES($1,$2,$3,$4,'automation','Title','Message',$5,$6,3,5,2,7,'boom',
                now() - interval '1 hour')",
        &[&id, &board, &item, &recipient, &key, &state],
    )
    .unwrap();
}

#[test]
fn failed_delivery_retry_is_state_scoped_and_rolls_back() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let missing = Uuid::new_v4();
    let failed = Uuid::new_v4();
    let delivered = Uuid::new_v4();
    seed_retry_delivery(&mut db, &fixture, failed, "failed");
    seed_retry_delivery(&mut db, &fixture, delivered, "delivered");

    let mut tx = db.transaction().unwrap();
    assert_eq!(
        notifications::retry_failed_delivery(&mut tx, missing).unwrap(),
        RetryOutcome::Missing
    );
    assert_eq!(
        notifications::retry_failed_delivery(&mut tx, delivered).unwrap(),
        RetryOutcome::NotFailed
    );
    assert_eq!(
        notifications::retry_failed_delivery(&mut tx, failed).unwrap(),
        RetryOutcome::Retried
    );
    tx.rollback().unwrap();
    assert_eq!(
        retry_row(&mut db, failed),
        ("failed".into(), Some("boom".into()), 3, 5, 2, 7, true, true)
    );
    assert_eq!(
        retry_row(&mut db, delivered),
        (
            "delivered".into(),
            Some("boom".into()),
            3,
            5,
            2,
            7,
            true,
            true
        )
    );

    let mut tx = db.transaction().unwrap();
    assert_eq!(
        notifications::retry_failed_delivery(&mut tx, failed).unwrap(),
        RetryOutcome::Retried
    );
    tx.commit().unwrap();
    assert_eq!(
        retry_row(&mut db, failed),
        ("pending".into(), None, 3, 0, 3, 8, true, true)
    );
    assert_eq!(
        retry_row(&mut db, delivered),
        (
            "delivered".into(),
            Some("boom".into()),
            3,
            5,
            2,
            7,
            true,
            true
        )
    );

    let mut tx = db.transaction().unwrap();
    assert_eq!(
        notifications::retry_failed_delivery(&mut tx, failed).unwrap(),
        RetryOutcome::NotFailed
    );
    tx.commit().unwrap();
    assert_eq!(
        retry_row(&mut db, failed),
        ("pending".into(), None, 3, 0, 3, 8, true, true)
    );
}

#[test]
fn inbox_materialization_uses_delivery_identity_and_never_overwrites() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let recipient = Uuid::new_v4();
    let id = enqueue(&mut db, &fixture, recipient, "delivery:materialize");
    let delivery = delivery_for(&fixture, id, recipient);

    let mut tx = db.transaction().unwrap();
    assert!(
        notifications::materialize_inbox_notification(&mut tx, &delivery, "submitting", false)
            .unwrap()
    );
    tx.commit().unwrap();
    let row = db
        .query_one(
            "SELECT id,delivery_id,board_id,item_id,automation_id,recipient_id,
                    kind,title,message,email_status,push_eligible,
                    read_at IS NULL,seen_at IS NULL,deleted_at IS NULL
             FROM inbox_notifications WHERE id=$1",
            &[&id],
        )
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), id);
    assert_eq!(row.get::<_, Uuid>(1), id);
    assert_eq!(row.get::<_, Uuid>(2), fixture.board.as_uuid());
    assert_eq!(row.get::<_, Uuid>(3), fixture.item);
    assert_eq!(row.get::<_, Option<Uuid>>(4), None);
    assert_eq!(row.get::<_, Uuid>(5), recipient);
    assert_eq!(row.get::<_, String>(6), "automation");
    assert_eq!(row.get::<_, String>(7), "Automation notification");
    assert_eq!(row.get::<_, String>(8), "Ink was renamed");
    assert_eq!(row.get::<_, String>(9), "submitting");
    assert!(!row.get::<_, bool>(10));
    assert!(row.get::<_, bool>(11));
    assert!(row.get::<_, bool>(12));
    assert!(row.get::<_, bool>(13));

    assert!(
        !notifications::materialize_inbox_notification(&mut db, &delivery, "unconfirmed", true)
            .unwrap()
    );
    let unchanged = db
        .query_one(
            "SELECT email_status,push_eligible FROM inbox_notifications WHERE id=$1",
            &[&id],
        )
        .unwrap();
    assert_eq!(unchanged.get::<_, String>(0), "submitting");
    assert!(!unchanged.get::<_, bool>(1));

    let rolled_back = enqueue(&mut db, &fixture, recipient, "delivery:rollback");
    let rolled_back_delivery = delivery_for(&fixture, rolled_back, recipient);
    let mut tx = db.transaction().unwrap();
    assert!(
        notifications::materialize_inbox_notification(
            &mut tx,
            &rolled_back_delivery,
            "not_requested",
            true
        )
        .unwrap()
    );
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM inbox_notifications WHERE id=$1",
            &[&rolled_back]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );
}

#[test]
fn read_at_compare_and_set_is_recipient_scoped_and_reversible() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let recipient = Uuid::new_v4();
    let other = Uuid::new_v4();
    let board = fixture.board.as_uuid();
    let item = fixture.item;
    let [readable, foreign, deleted, untouched] = std::array::from_fn(|_| Uuid::new_v4());
    for (id, owner, is_deleted) in [
        (readable, recipient, false),
        (foreign, other, false),
        (deleted, recipient, true),
        (untouched, recipient, false),
    ] {
        db.execute(
            "INSERT INTO inbox_notifications(
                 id,board_id,item_id,recipient_id,kind,title,message,deleted_at)
             VALUES($1,$2,$3,$4,'assignment','Assigned','Review',
                    CASE WHEN $5 THEN now() END)",
            &[&id, &board, &item, &owner, &is_deleted],
        )
        .unwrap();
    }

    let mut tx = db.transaction().unwrap();
    let first = notifications::set_read_at(&mut tx, recipient, &[readable, foreign, deleted], None)
        .ok()
        .unwrap();
    assert_eq!(first.ids, vec![readable]);
    assert!(first.read_at.ends_with('Z'));
    tx.commit().unwrap();
    let stored: String = db
        .query_one(
            r#"SELECT to_char(read_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
               FROM inbox_notifications WHERE id=$1"#,
            &[&readable],
        )
        .unwrap()
        .get(0);
    assert_eq!(stored, first.read_at);
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM inbox_notifications WHERE id=ANY($1) AND read_at IS NOT NULL",
            &[&vec![foreign, deleted]]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );

    let mut tx = db.transaction().unwrap();
    let again = notifications::set_read_at(&mut tx, recipient, &[readable], None)
        .ok()
        .unwrap();
    assert!(again.ids.is_empty());
    let wrong_recipient =
        notifications::set_read_at(&mut tx, other, &[readable], Some(&first.read_at))
            .ok()
            .unwrap();
    assert!(wrong_recipient.ids.is_empty());
    let stale = notifications::set_read_at(
        &mut tx,
        recipient,
        &[readable],
        Some("2000-01-01T00:00:00Z"),
    )
    .ok()
    .unwrap();
    assert!(stale.ids.is_empty());
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            r#"SELECT to_char(read_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
               FROM inbox_notifications WHERE id=$1"#,
            &[&readable],
        )
        .unwrap()
        .get::<_, String>(0),
        first.read_at
    );

    // Deleted rows are excluded even when their read timestamp matches.
    db.execute(
        "UPDATE inbox_notifications
         SET read_at=$2::text::timestamptz, deleted_at=now() WHERE id=$1",
        &[&deleted, &first.read_at],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    let undo = notifications::set_read_at(
        &mut tx,
        recipient,
        &[readable, deleted],
        Some(&first.read_at),
    )
    .ok()
    .unwrap();
    assert_eq!(undo.ids, vec![readable]);
    assert_eq!(undo.read_at, first.read_at);
    tx.commit().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT read_at IS NULL FROM inbox_notifications WHERE id=$1",
            &[&readable]
        )
        .unwrap()
        .get::<_, bool>(0),
        true
    );
    let deleted_state = db
        .query_one(
            "SELECT read_at=$2::text::timestamptz, deleted_at IS NOT NULL
             FROM inbox_notifications WHERE id=$1",
            &[&deleted, &first.read_at],
        )
        .unwrap();
    assert!(deleted_state.get::<_, bool>(0));
    assert!(deleted_state.get::<_, bool>(1));

    let mut tx = db.transaction().unwrap();
    let pending = notifications::set_read_at(&mut tx, recipient, &[untouched], None)
        .ok()
        .unwrap();
    assert_eq!(pending.ids, vec![untouched]);
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM inbox_notifications
             WHERE id=ANY($1) AND read_at IS NOT NULL",
            &[&vec![untouched]]
        )
        .unwrap()
        .get::<_, i64>(0),
        0
    );

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        notifications::set_read_at(&mut tx, recipient, &[untouched], Some("not a timestamp")),
        Err(NotificationError::Invalid)
    ));
    tx.rollback().unwrap();
}
