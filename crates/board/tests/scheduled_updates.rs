use boardcraft_board::scheduled_updates::{
    NewScheduledUpdate, ScheduledState, cancel, edit, list, prepare_publish_now, publish_due,
    publish_one, read_one, retry, schedule, schedule_rich,
};
use boardcraft_board::store::conversations::{ConversationError, PostAttachment};
use boardcraft_board::{Board, BoardId, ItemId, store};
use postgres::Client;
use uuid::Uuid;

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
        let schema = format!("scheduled_{}", Uuid::new_v4().simple());
        let mut db = reconnect(&config, "public");
        db.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path TO {schema}"
        ))
        .unwrap();
        store::migrate(&mut db).unwrap();
        db.batch_execute(concat!(
            include_str!("../../account/migrations/0001_account_session.sql"),
            "\n",
            include_str!("../../account/migrations/0002_owner.sql"),
            "\n",
            include_str!("../../account/migrations/0003_teams.sql"),
            "\n",
            include_str!("../../account/migrations/0004_directory.sql")
        ))
        .unwrap();
        let mut tx = db.transaction().unwrap();
        tx.batch_execute(include_str!(
            "../../boardcraft-server/migrations/0011_scheduled_updates.sql"
        ))
        .unwrap();
        tx.batch_execute(include_str!(
            "../../boardcraft-server/migrations/0015_scheduled_update_management.sql"
        ))
        .unwrap();
        tx.batch_execute(include_str!(
            "../../boardcraft-server/migrations/0016_scheduled_update_files.sql"
        ))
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

fn seed(db: &mut Client) -> (Uuid, Uuid, Uuid) {
    let board = BoardId::new(Uuid::new_v4()).unwrap();
    let item = ItemId::new(Uuid::new_v4()).unwrap();
    let author = Uuid::new_v4();
    let mut seed = Board::new(board);
    seed.add_item(item, "Scheduled item").unwrap();
    store::create_board(db, &seed).unwrap();
    (board.as_uuid(), item.as_uuid(), author)
}

fn future(db: &mut Client, seconds: i32) -> String {
    db.query_one(
        "SELECT to_char((clock_timestamp() + ($1::int * interval '1 second'))
            AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')",
        &[&seconds],
    )
    .unwrap()
    .get(0)
}

fn item_revision(db: &mut Client, board: Uuid, item: Uuid) -> i64 {
    db.query_one(
        "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
        &[&board, &item],
    )
    .unwrap()
    .get(0)
}

fn rich_input(
    id: Uuid,
    expected_revision: i64,
    html: &str,
    format: &str,
    scheduled_at: String,
) -> NewScheduledUpdate {
    NewScheduledUpdate {
        id,
        parent_id: None,
        expected_revision,
        html: html.into(),
        format: format.into(),
        scheduled_at,
        attachments: Vec::new(),
    }
}

#[test]
fn a_due_update_publishes_once_and_a_future_one_stays_pending() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let due = Uuid::new_v4();
    let future = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    schedule(&mut tx, due, board, item, author, "Due body", 0).unwrap();
    tx.execute(
        "INSERT INTO scheduled_updates(
            id,board_id,item_id,author_id,body,scheduled_at,state,next_attempt_at)
         VALUES($1,$2,$3,$4,'Future body',now()+interval '1 hour','pending',now()+interval '1 hour')",
        &[&future, &board, &item, &author],
    )
    .unwrap();
    tx.commit().unwrap();

    assert_eq!(publish_due(&mut db).unwrap(), 1);
    let state: String = db
        .query_one("SELECT state FROM scheduled_updates WHERE id=$1", &[&due])
        .unwrap()
        .get(0);
    assert_eq!(state, "published");
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM item_updates WHERE id=$1 AND body='Due body'",
            &[&due]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    let pending: String = db
        .query_one(
            "SELECT state FROM scheduled_updates WHERE id=$1",
            &[&future],
        )
        .unwrap()
        .get(0);
    assert_eq!(pending, "pending");

    // A replay of the same receipt publishes nothing again.
    db.execute(
        "UPDATE scheduled_updates SET state='pending',next_attempt_at=now() WHERE id=$1",
        &[&due],
    )
    .unwrap();
    assert_eq!(publish_due(&mut db).unwrap(), 1);
    assert_eq!(
        db.query_one("SELECT count(*) FROM item_updates WHERE id=$1", &[&due])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn a_removed_item_fails_permanently_without_publishing() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let due = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    schedule(&mut tx, due, board, item, author, "Removed body", 0).unwrap();
    tx.commit().unwrap();
    db.execute(
        "UPDATE board_items SET state=1 WHERE board_id=$1 AND id=$2",
        &[&board, &item],
    )
    .unwrap();
    assert_eq!(publish_due(&mut db).unwrap(), 0);
    let row = db
        .query_one(
            "SELECT state,next_attempt_at IS NULL,error FROM scheduled_updates WHERE id=$1",
            &[&due],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "failed");
    assert!(row.get::<_, bool>(1));
    assert!(row.get::<_, Option<String>>(2).is_some());
    assert_eq!(
        db.query_one("SELECT count(*) FROM item_updates", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}

#[test]
fn lifecycle_publish_and_mark_failed_bump_item_revision_once() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let revision = |db: &mut Client| -> i64 {
        db.query_one(
            "SELECT revision FROM board_items WHERE board_id=$1 AND id=$2",
            &[&board, &item],
        )
        .unwrap()
        .get(0)
    };
    let before = revision(&mut db);
    let legacy = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    schedule(&mut tx, legacy, board, item, author, "Legacy body", 0).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        revision(&mut db),
        before + 1,
        "legacy schedule bumps the item revision once"
    );
    let bad = Uuid::new_v4();
    let file = Uuid::new_v4();
    db.execute(
        "INSERT INTO scheduled_updates(
            id,board_id,item_id,author_id,body,html,body_source,body_format,mention_ids,
            scheduled_at,state,next_attempt_at,file_id,file_name,file_content,file_size,
            file_content_type,file_sha256,inline_width)
         VALUES($1,$2,$3,$4,'<p>x</p>','<p>x</p>','<p>x</p>','html','{}',now(),'pending',now(),
                $5,$6,$7,1,'image/png',$8,480)",
        &[
            &bad,
            &board,
            &item,
            &author,
            &file,
            &"a".repeat(300),
            &vec![1u8],
            &vec![0u8; 32],
        ],
    )
    .unwrap();
    assert_eq!(publish_due(&mut db).unwrap(), 1);
    let row = db
        .query_one(
            "SELECT state,published_at IS NOT NULL,next_attempt_at IS NULL,body_format,html,
                    body_source
             FROM scheduled_updates WHERE id=$1",
            &[&legacy],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "published");
    assert!(row.get::<_, bool>(1));
    assert!(row.get::<_, bool>(2));
    assert_eq!(row.get::<_, String>(3), "markdown");
    assert_eq!(row.get::<_, String>(4), "");
    assert_eq!(row.get::<_, String>(5), "Legacy body");
    let failed = db
        .query_one(
            "SELECT state,error IS NOT NULL,revision FROM scheduled_updates WHERE id=$1",
            &[&bad],
        )
        .unwrap();
    assert_eq!(failed.get::<_, String>(0), "failed");
    assert!(failed.get::<_, bool>(1));
    assert_eq!(failed.get::<_, i32>(2), 2);
    assert_eq!(
        revision(&mut db),
        before + 3,
        "one bump for legacy schedule, one for publish success, one for mark_failed"
    );
}

#[test]
fn rich_schedule_replays_idempotently_and_rejects_conflicts_in_savepoints() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let id = Uuid::new_v4();
    let when = future(&mut db, 120);
    let input = rich_input(id, 1, "<p><b>Planned</b> update</p>", "html", when.clone());

    let mut tx = db.transaction().unwrap();
    let created = schedule_rich(&mut tx, board, item, author, &input).unwrap();
    tx.commit().unwrap();
    assert_eq!(created.state, ScheduledState::Pending);
    assert_eq!(created.revision, 1);
    assert_eq!(created.author_id, author);
    assert!(created.html.contains("<b>Planned</b>"));
    assert_eq!(created.body_format, "html");
    assert_eq!(created.parent_id, None);
    assert!(created.published_at.is_none());
    assert_eq!(created.automatic_attempts, 0);
    assert_eq!(item_revision(&mut db, board, item), 2);

    // Identical replay returns the accepted intent without a second revision bump.
    let mut tx = db.transaction().unwrap();
    assert_eq!(
        schedule_rich(&mut tx, board, item, author, &input).unwrap(),
        created
    );
    tx.commit().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 2);

    // Changed content, format or instant conflicts instead of updating the intent.
    let later = future(&mut db, 180);
    let conflicting = [
        rich_input(id, 1, "<p>Different</p>", "html", when.clone()),
        rich_input(
            id,
            1,
            "<p><b>Planned</b> update</p>",
            "markdown",
            when.clone(),
        ),
        rich_input(id, 1, "<p><b>Planned</b> update</p>", "html", later),
    ];
    for input in &conflicting {
        let mut tx = db.transaction().unwrap();
        assert!(matches!(
            schedule_rich(&mut tx, board, item, author, input),
            Err(ConversationError::Conflict)
        ));
        tx.rollback().unwrap();
    }

    // Invalid formats and instants are rejected without poisoning the caller's transaction.
    let fresh = Uuid::new_v4();
    let past = future(&mut db, -60);
    let too_far = future(&mut db, 60 * 60 * 24 * 370);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        schedule_rich(
            &mut tx,
            board,
            item,
            author,
            &rich_input(fresh, 2, "<p>x</p>", "plain", when.clone()),
        ),
        Err(ConversationError::Invalid)
    ));
    assert!(matches!(
        schedule_rich(
            &mut tx,
            board,
            item,
            author,
            &rich_input(fresh, 2, "<p>x</p>", "html", "not a timestamp".into()),
        ),
        Err(ConversationError::Invalid)
    ));
    assert!(matches!(
        schedule_rich(
            &mut tx,
            board,
            item,
            author,
            &rich_input(fresh, 2, "<p>x</p>", "html", past),
        ),
        Err(ConversationError::Invalid)
    ));
    assert!(matches!(
        schedule_rich(
            &mut tx,
            board,
            item,
            author,
            &rich_input(fresh, 2, "<p>x</p>", "html", too_far),
        ),
        Err(ConversationError::Invalid)
    ));
    // The savepoint rollbacks leave this transaction able to keep working and commit.
    let accepted = rich_input(fresh, 2, "<p>Accepted after rejections</p>", "html", when);
    assert!(schedule_rich(&mut tx, board, item, author, &accepted).is_ok());
    tx.commit().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 3);
    assert_eq!(
        read_one(&mut db, fresh).unwrap().state,
        ScheduledState::Pending
    );

    // A cancelled identity can no longer replay its schedule intent.
    let mut tx = db.transaction().unwrap();
    let cancelled = cancel(
        &mut tx,
        board,
        item,
        id,
        created.revision as i32,
        author,
        false,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(cancelled.state, ScheduledState::Cancelled);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        schedule_rich(&mut tx, board, item, author, &input),
        Err(ConversationError::Conflict)
    ));
    tx.rollback().unwrap();
}

#[test]
fn rich_schedule_rolls_back_with_caller_and_guards_revisions_parent_and_files() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let when = future(&mut db, 120);

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        schedule_rich(
            &mut tx,
            board,
            item,
            author,
            &rich_input(Uuid::new_v4(), 0, "<p>x</p>", "html", when.clone()),
        ),
        Err(ConversationError::Conflict)
    ));
    assert!(matches!(
        schedule_rich(
            &mut tx,
            board,
            item,
            author,
            &rich_input(Uuid::new_v4(), 2, "<p>x</p>", "html", when.clone()),
        ),
        Err(ConversationError::Conflict)
    ));
    let mut orphan = rich_input(Uuid::new_v4(), 1, "<p>Reply</p>", "html", when.clone());
    orphan.parent_id = Some(Uuid::new_v4());
    assert!(matches!(
        schedule_rich(&mut tx, board, item, author, &orphan),
        Err(ConversationError::Invalid)
    ));
    tx.rollback().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 1);

    let photo_id = Uuid::new_v4();
    let photo = b"\x89PNG\r\n\x1a\nscheduled-png-preview".to_vec();
    let mut with_photo = rich_input(Uuid::new_v4(), 1, "<p>Attached</p>", "html", when.clone());
    with_photo.attachments = vec![PostAttachment {
        id: photo_id,
        name: "photo.png".into(),
        content: photo.clone(),
    }];
    let mut tx = db.transaction().unwrap();
    let created = schedule_rich(&mut tx, board, item, author, &with_photo).unwrap();
    tx.commit().unwrap();
    assert_eq!(created.file_id, Some(photo_id));
    assert_eq!(created.file_name.as_deref(), Some("photo.png"));
    assert_eq!(created.file_size, Some(photo.len() as i64));
    assert_eq!(created.file_content_type.as_deref(), Some("image/png"));
    assert!(
        created
            .html
            .contains(&format!("data-reference-attachment=\"{photo_id}\""))
    );
    assert_eq!(item_revision(&mut db, board, item), 2);

    let mut duplicate_file = rich_input(Uuid::new_v4(), 2, "<p>Again</p>", "html", when.clone());
    duplicate_file.attachments = vec![PostAttachment {
        id: photo_id,
        name: "photo.png".into(),
        content: photo.clone(),
    }];
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        schedule_rich(&mut tx, board, item, author, &duplicate_file),
        Err(ConversationError::Conflict)
    ));
    let mut two_files = rich_input(Uuid::new_v4(), 2, "<p>Two</p>", "html", when.clone());
    two_files.attachments = vec![
        PostAttachment {
            id: photo_id,
            name: "photo.png".into(),
            content: photo.clone(),
        },
        PostAttachment {
            id: Uuid::new_v4(),
            name: "second.png".into(),
            content: photo.clone(),
        },
    ];
    assert!(matches!(
        schedule_rich(&mut tx, board, item, author, &two_files),
        Err(ConversationError::Invalid)
    ));
    let mut bad_name = rich_input(Uuid::new_v4(), 2, "<p>Bad name</p>", "html", when.clone());
    bad_name.attachments = vec![PostAttachment {
        id: Uuid::new_v4(),
        name: "   ".into(),
        content: photo,
    }];
    assert!(matches!(
        schedule_rich(&mut tx, board, item, author, &bad_name),
        Err(ConversationError::Invalid)
    ));
    tx.rollback().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 2);

    // A caller rollback leaves neither the durable intent nor its revision bump.
    let rolled_back = Uuid::new_v4();
    let mut tx = db.transaction().unwrap();
    schedule_rich(
        &mut tx,
        board,
        item,
        author,
        &rich_input(rolled_back, 2, "<p>Rolled back</p>", "html", when),
    )
    .unwrap();
    let state: String = tx
        .query_one(
            "SELECT state FROM scheduled_updates WHERE id=$1",
            &[&rolled_back],
        )
        .unwrap()
        .get(0);
    assert_eq!(state, "pending");
    tx.rollback().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 2);
    assert!(
        db.query_opt(
            "SELECT id FROM scheduled_updates WHERE id=$1",
            &[&rolled_back]
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn rich_publish_fails_permanently_when_the_replied_to_root_disappears() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let root = Uuid::new_v4();
    db.execute(
        "INSERT INTO item_updates(id,board_id,item_id,author_id,body)
         VALUES($1,$2,$3,$4,'Root')",
        &[&root, &board, &item, &author],
    )
    .unwrap();
    let id = Uuid::new_v4();
    let mut input = rich_input(id, 1, "<p>Reply plan</p>", "html", future(&mut db, 120));
    input.parent_id = Some(root);
    let mut tx = db.transaction().unwrap();
    let created = schedule_rich(&mut tx, board, item, author, &input).unwrap();
    tx.commit().unwrap();
    assert_eq!(created.parent_id, Some(root));
    assert_eq!(item_revision(&mut db, board, item), 2);
    db.execute("UPDATE item_updates SET deleted=true WHERE id=$1", &[&root])
        .unwrap();
    db.execute(
        "UPDATE scheduled_updates SET next_attempt_at=now() WHERE id=$1",
        &[&id],
    )
    .unwrap();

    assert_eq!(publish_due(&mut db).unwrap(), 0);
    assert_eq!(publish_one(&mut db, id).unwrap(), false);
    let row = db
        .query_one(
            "SELECT state,next_attempt_at IS NULL,error,attempts,automatic_attempts
             FROM scheduled_updates WHERE id=$1",
            &[&id],
        )
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "failed");
    assert!(row.get::<_, bool>(1));
    assert_eq!(
        row.get::<_, Option<String>>(2).as_deref(),
        Some("The replied-to update is no longer available.")
    );
    assert_eq!(row.get::<_, i32>(3), 1);
    assert_eq!(row.get::<_, i32>(4), 1);
    assert_eq!(item_revision(&mut db, board, item), 3);
    assert_eq!(
        db.query_one("SELECT count(*) FROM item_updates WHERE id=$1", &[&id])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}

#[test]
fn management_operations_check_revision_state_and_access() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let (board, item, author) = seed(&mut db);
    let outsider = Uuid::new_v4();
    let when = future(&mut db, 120);
    let id = Uuid::new_v4();
    let input = rich_input(id, 1, "<p>Managed</p>", "html", when.clone());
    let mut tx = db.transaction().unwrap();
    schedule_rich(&mut tx, board, item, author, &input).unwrap();
    tx.commit().unwrap();

    // Listing is author-scoped unless the caller is the owner; offsets stay bounded.
    let mut tx = db.transaction().unwrap();
    assert!(
        list(&mut tx, board, item, outsider, false, 0)
            .unwrap()
            .posts
            .is_empty()
    );
    assert_eq!(
        list(&mut tx, board, item, outsider, true, 0)
            .unwrap()
            .posts
            .len(),
        1
    );
    assert_eq!(
        list(&mut tx, board, item, author, false, 0)
            .unwrap()
            .posts
            .len(),
        1
    );
    assert!(matches!(
        list(&mut tx, board, item, author, false, 100_001),
        Err(ConversationError::Invalid)
    ));
    // Wrong item or board is missing rather than a cross-item read.
    assert!(matches!(
        list(&mut tx, board, Uuid::new_v4(), author, true, 0),
        Err(ConversationError::Missing)
    ));
    tx.rollback().unwrap();

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        edit(
            &mut tx,
            board,
            item,
            id,
            99,
            "<p>Stale</p>",
            "html",
            author,
            false
        ),
        Err(ConversationError::Conflict)
    ));
    assert!(matches!(
        edit(
            &mut tx,
            board,
            item,
            id,
            1,
            "<p>Bad</p>",
            "plain",
            author,
            false
        ),
        Err(ConversationError::Content(_))
    ));
    assert!(matches!(
        edit(
            &mut tx,
            board,
            item,
            id,
            1,
            "<p>Hijack</p>",
            "html",
            outsider,
            false
        ),
        Err(ConversationError::Forbidden)
    ));
    let edited = edit(
        &mut tx,
        board,
        item,
        id,
        1,
        "<p>Edited</p>",
        "html",
        author,
        false,
    )
    .unwrap();
    assert_eq!(edited.revision, 2);
    assert_eq!(edited.body_source, "<p>Edited</p>");
    tx.commit().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 3);

    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        cancel(&mut tx, board, item, id, 1, author, false),
        Err(ConversationError::Conflict)
    ));
    assert!(matches!(
        cancel(&mut tx, board, item, id, 2, outsider, false),
        Err(ConversationError::Forbidden)
    ));
    let cancelled = cancel(&mut tx, board, item, id, 2, author, false).unwrap();
    assert_eq!(cancelled.state, ScheduledState::Cancelled);
    assert_eq!(cancelled.revision, 3);
    let again = cancel(&mut tx, board, item, id, 2, author, false).unwrap();
    assert_eq!(again, cancelled, "cancelling a cancelled row is idempotent");
    assert!(matches!(
        edit(
            &mut tx,
            board,
            item,
            id,
            3,
            "<p>After</p>",
            "html",
            author,
            false
        ),
        Err(ConversationError::Conflict)
    ));
    assert!(matches!(
        retry(&mut tx, board, item, id, 3, &when, author, false),
        Err(ConversationError::Conflict)
    ));
    assert!(matches!(
        retry(
            &mut tx,
            board,
            item,
            id,
            2,
            "not a timestamp",
            author,
            false
        ),
        Err(ConversationError::Invalid)
    ));
    tx.commit().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 4);

    // Retry resets automatic state for a failed row; publish-now makes it due once.
    let failed = Uuid::new_v4();
    let failed_input = rich_input(failed, 4, "<p>Will fail</p>", "html", when.clone());
    let mut tx = db.transaction().unwrap();
    schedule_rich(&mut tx, board, item, author, &failed_input).unwrap();
    tx.commit().unwrap();
    db.execute(
        "UPDATE scheduled_updates
         SET state='failed',attempts=2,automatic_attempts=2,error='Fetch failed',
             next_attempt_at=NULL
         WHERE id=$1",
        &[&failed],
    )
    .unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        prepare_publish_now(&mut tx, board, item, failed, 1, outsider, false),
        Err(ConversationError::Forbidden)
    ));
    assert!(matches!(
        prepare_publish_now(&mut tx, board, item, failed, 99, author, false),
        Err(ConversationError::Conflict)
    ));
    let (due, publish) =
        prepare_publish_now(&mut tx, board, item, failed, 1, author, false).unwrap();
    assert!(publish);
    assert_eq!(due.state, ScheduledState::Pending);
    assert_eq!(due.revision, 2);
    assert_eq!(due.automatic_attempts, 0);
    tx.commit().unwrap();
    db.execute(
        "UPDATE scheduled_updates
         SET state='failed',attempts=3,automatic_attempts=2,error='Still failed',
             next_attempt_at=NULL
         WHERE id=$1",
        &[&failed],
    )
    .unwrap();
    let retry_time = future(&mut db, 600);
    let mut tx = db.transaction().unwrap();
    assert!(matches!(
        retry(&mut tx, board, item, failed, 1, &retry_time, author, false),
        Err(ConversationError::Conflict)
    ));
    let retried = retry(&mut tx, board, item, failed, 2, &retry_time, author, false).unwrap();
    assert_eq!(retried.state, ScheduledState::Pending);
    assert_eq!(retried.automatic_attempts, 0);
    assert_eq!(retried.error, None);
    assert_eq!(retried.scheduled_at, retry_time);
    assert_eq!(retried.revision, 3);
    tx.commit().unwrap();
    assert_eq!(item_revision(&mut db, board, item), 6);
}
