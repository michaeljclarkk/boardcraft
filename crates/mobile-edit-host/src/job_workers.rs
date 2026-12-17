//! Durable job handlers wired into the persistent application. The engine
//! lives in `boardcraft-jobs`; this module describes the accepted work.
use boardcraft_jobs::{Context, JobError, Runner, Worker};
use postgres::Client;
use serde_json::json;
use uuid::Uuid;

/// The only recurring definition with a ported business body. The remaining
/// reference sweeps need imports, captures, conversations, Aircall, Pal
/// or notification delivery, which their own areas still own.
const PURGE_DELETED_FILES: &str = "purge-deleted-files";
const PURGE_FILE: &str = "purge-file";
const DELIVER_LOCAL_NOTIFICATIONS: &str = "deliver-local-notifications";
const RUN_BOARD_IMPORTS: &str = "run-board-imports";
const CAPTURE_MONDAY_BOARDS: &str = "capture-monday-boards";
const CONNECT_SELECTED_MONDAY_BOARDS: &str = "connect-selected-monday-boards";
const PUBLISH_SCHEDULED_UPDATES: &str = "publish-scheduled-updates";
const RUN_PAL_TURNS: &str = "run-pal-turns";
const PAL_TURN: &str = "pal-turn";

pub(super) fn start(client: Client, hub: crate::realtime::Hub) -> Result<Runner, &'static str> {
    let worker = Worker::new(client)
        .register(PURGE_FILE, purge_file)
        .register(PURGE_DELETED_FILES, purge_file)
        .register(DELIVER_LOCAL_NOTIFICATIONS, move |ctx| deliver_local_notifications(ctx,&hub))
        .register(RUN_BOARD_IMPORTS, run_board_imports)
        .register(CAPTURE_MONDAY_BOARDS, capture_monday_boards)
        .register(
            CONNECT_SELECTED_MONDAY_BOARDS,
            connect_selected_monday_boards,
        )
        .register(PUBLISH_SCHEDULED_UPDATES, publish_scheduled_updates)
        .register(RUN_PAL_TURNS, run_pal_turns)
        .register(PAL_TURN, pal_turn)
        .register_recurring(PURGE_DELETED_FILES, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?
        .register_recurring(DELIVER_LOCAL_NOTIFICATIONS, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?
        .register_recurring(RUN_BOARD_IMPORTS, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?
        .register_recurring(CAPTURE_MONDAY_BOARDS, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?
        .register_recurring(CONNECT_SELECTED_MONDAY_BOARDS, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?
        .register_recurring(PUBLISH_SCHEDULED_UPDATES, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?
        .register_recurring(RUN_PAL_TURNS, "* * * * *")
        .map_err(|_| "cannot register the recurring durable jobs")?;
    Ok(worker.spawn())
}

fn run_pal_turns(context: &mut Context<'_>) -> Result<(), JobError> {
    crate::pal::sweep(context.db).map_err(|error| {
        log::error!("pal turn sweep failed: {error}");
        JobError::retry("The pal turn sweep could not finish.")
    })?;
    Ok(())
}

fn pal_turn(context: &mut Context<'_>) -> Result<(), JobError> {
    let turn = context
        .payload
        .get("turn_id")
        .and_then(|value| value.as_str())
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or_else(|| JobError::permanent("The pal turn job has an invalid identity."))?;
    crate::pal::run_turn(context.db, turn).map_err(|error| {
        log::error!("pal turn {turn} failed: {error}");
        JobError::retry("The pal turn worker could not finish.")
    })?;
    Ok(())
}

fn publish_scheduled_updates(context: &mut Context<'_>) -> Result<(), JobError> {
    crate::scheduled_updates::publish_due(context.db).map_err(|error| {
        log::error!("scheduled update sweep failed sqlstate={:?}", error.code());
        JobError::retry("The scheduled update sweep could not finish.")
    })?;
    Ok(())
}

fn capture_monday_boards(context: &mut Context<'_>) -> Result<(), JobError> {
    crate::monday_capture::process_due(context.db, 1).map_err(|error| {
        log::error!("Monday capture sweep failed: {error}");
        JobError::retry("The Monday capture worker could not finish.")
    })?;
    Ok(())
}

fn connect_selected_monday_boards(context: &mut Context<'_>) -> Result<(), JobError> {
    boardcraft_board::store::monday::resolve_sets(context.db, 20).map_err(|error| {
        log::error!("Monday import-set resolution failed: {error:?}");
        JobError::retry("The Monday import-set worker could not finish.")
    })?;
    Ok(())
}

/// Nudge the capture worker from the owning transaction so an accepted capture
/// starts immediately; the recurring sweep still recovers a lost nudge.
pub(super) fn queue_capture(
    transaction: &mut postgres::Transaction<'_>,
    id: Uuid,
    revision: i64,
) -> Result<(), boardcraft_jobs::Error> {
    let job = boardcraft_jobs::NewJob::new(CAPTURE_MONDAY_BOARDS)
        .idempotency_key(format!("capture-monday:{id}:{revision}"));
    boardcraft_jobs::enqueue(transaction, &job).map(|_| ())
}

pub(super) fn queue_set_resolution(
    transaction: &mut postgres::Transaction<'_>,
    id: Uuid,
) -> Result<(), boardcraft_jobs::Error> {
    let job = boardcraft_jobs::NewJob::new(CONNECT_SELECTED_MONDAY_BOARDS)
        .idempotency_key(format!("connect-monday:{id}"));
    boardcraft_jobs::enqueue(transaction, &job).map(|_| ())
}

/// Accept one pal turn into the durable worker. The chat/turn receipt is
/// committed in the same transaction, so a lost nudge leaves queued work that
/// the recurring sweep recovers.
pub(super) fn queue_pal_turn(
    transaction: &mut postgres::Transaction<'_>,
    turn: Uuid,
) -> Result<(), boardcraft_jobs::Error> {
    let job = boardcraft_jobs::NewJob::new(PAL_TURN)
        .idempotency_key(format!("pal-turn:{turn}"))
        .payload(serde_json::json!({ "turn_id": turn }));
    boardcraft_jobs::enqueue(transaction, &job).map(|_| ())
}

fn run_board_imports(context: &mut Context<'_>) -> Result<(), JobError> {
    boardcraft_board::store::item_import::process_due(context.db, 4).map_err(|error| {
        log::error!("board import sweep failed: {error:?}");
        JobError::retry("The board import worker could not finish.")
    })?;
    Ok(())
}

fn deliver_local_notifications(context: &mut Context<'_>,hub:&crate::realtime::Hub) -> Result<(), JobError> {
    crate::notification_delivery::deliver_connected(context.db,hub).map_err(|error| {
        log::error!(
            "notification delivery sweep failed sqlstate={:?}",
            error.code()
        );
        JobError::retry("The notification delivery sweep could not finish.")
    })?;
    Ok(())
}

/// The queue payload carries one file, while the recurring sweep carries none
/// and discovers deleted files whose enqueue was lost with a stopped process.
/// Both paths only empty an already-hidden body and record the purge receipt,
/// so replaying either is safe.
fn purge_file(context: &mut Context<'_>) -> Result<(), JobError> {
    let file = match context.payload.get("file_id") {
        Some(value) => Some(
            value
                .as_str()
                .and_then(|value| Uuid::parse_str(value).ok())
                .ok_or_else(|| {
                    JobError::permanent("The purge job has an invalid file identity.")
                })?,
        ),
        None => None,
    };
    let mut transaction = context
        .db
        .transaction()
        .map_err(|_| JobError::retry("The file purge could not start its transaction."))?;
    if let Some(file) = file {
        transaction
            .execute(
                "UPDATE column_files SET content='', content_purged_at=now()
                 WHERE id=$1 AND deleted AND content_purged_at IS NULL",
                &[&file],
            )
            .map_err(|_| JobError::retry("The deleted file could not be purged."))?;
    } else {
        transaction
            .execute(
                "UPDATE column_files SET content='', content_purged_at=now()
                 WHERE id IN (
                     SELECT id FROM column_files
                     WHERE deleted AND content_purged_at IS NULL
                     ORDER BY created_at, id
                     LIMIT 50
                 )",
                &[],
            )
            .map_err(|_| JobError::retry("The deleted files could not be purged."))?;
    }
    transaction
        .commit()
        .map_err(|_| JobError::retry("The file purge could not be committed."))
}

/// Enqueue the purge receipt beside the accepted deletion. The caller supplies
/// its transaction so a rolled-back delete leaves no job.
pub(super) fn queue_file_purge(
    transaction: &mut postgres::Transaction<'_>,
    file: Uuid,
) -> Result<(), boardcraft_jobs::Error> {
    let job = boardcraft_jobs::NewJob::new(PURGE_FILE)
        .idempotency_key(format!("purge-file:{file}"))
        .payload(json!({ "file_id": file }));
    boardcraft_jobs::enqueue(transaction, &job).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardcraft_board::{Board, BoardId, ItemId, store};
    use postgres::{Client, Config, NoTls};

    struct Fixture {
        config: Config,
        schema: String,
    }

    impl Fixture {
        fn new() -> Self {
            let url = std::env::var("RUSTDAY_TEST_DATABASE_URL")
                .expect("RUSTDAY_TEST_DATABASE_URL must name a disposable test database");
            let config: Config = url.parse().unwrap();
            assert_eq!(config.get_dbname(), Some("rustday_test"));
            let schema = format!("jobs_host_{}", Uuid::new_v4().simple());
            let mut db = reconnect(&config, "public");
            db.batch_execute(&format!(
                "CREATE SCHEMA {schema}; SET search_path TO {schema}"
            ))
            .unwrap();
            store::migrate(&mut db).unwrap();
            boardcraft_jobs::migrate(&mut db).unwrap();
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

    fn reconnect(config: &Config, schema: &str) -> Client {
        let mut client = config.connect(NoTls).unwrap();
        client
            .batch_execute(&format!("SET search_path TO {schema}"))
            .unwrap();
        client
    }

    fn seed_file(db: &mut Client) -> (BoardId, ItemId, Uuid, Uuid) {
        let board = BoardId::new(Uuid::new_v4()).unwrap();
        let item = ItemId::new(Uuid::new_v4()).unwrap();
        let column = Uuid::new_v4();
        let actor = Uuid::new_v4();
        let file = Uuid::new_v4();
        let mut seed = Board::new(board);
        seed.add_item(item, "Review artwork").unwrap();
        store::create_board(db, &seed).unwrap();
        db.execute(
            "INSERT INTO board_columns(id,board_id,title,kind,position) VALUES($1,$2,'Files','files',1)",
            &[&column, &board.as_uuid()],
        )
        .unwrap();
        let mut tx = db.transaction().unwrap();
        store::upload_file(
            &mut tx,
            board,
            column,
            item,
            actor,
            &store::UploadColumnFile::new(file, "review.txt".into(), b"original".to_vec(), 1, 1),
        )
        .unwrap();
        tx.commit().unwrap();
        (board, item, column, file)
    }

    #[test]
    fn a_removed_file_is_queued_in_the_same_transaction_and_purged_once() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (board, item, column, file) = seed_file(&mut db);

        let mut tx = db.transaction().unwrap();
        store::remove_file(
            &mut tx,
            board,
            column,
            item,
            file,
            Uuid::new_v4(),
            true,
            store::RemoveColumnFile::new(2, 1),
        )
        .unwrap();
        queue_file_purge(&mut tx, file).unwrap();
        tx.commit().unwrap();

        let job = db
            .query_one(
                "SELECT id,name,state FROM job_queue WHERE name=$1",
                &[&PURGE_FILE],
            )
            .unwrap();
        assert_eq!(job.get::<_, String>(1), PURGE_FILE);
        assert_eq!(job.get::<_, String>(2), "queued");
        let job_id: Uuid = job.get(0);
        let mut context = Context {
            db: &mut db,
            job_id,
            name: PURGE_FILE,
            attempt: 1,
            max_attempts: 5,
            payload: json!({ "file_id": file }),
        };
        purge_file(&mut context).unwrap();
        let row = db
            .query_one(
                "SELECT octet_length(content),content_purged_at IS NOT NULL,size,name
                 FROM column_files WHERE id=$1",
                &[&file],
            )
            .unwrap();
        assert_eq!(row.get::<_, i32>(0), 0);
        assert!(row.get::<_, bool>(1));
        assert_eq!(row.get::<_, i64>(2), 8);
        assert_eq!(row.get::<_, String>(3), "review.txt");

        // Replay is accepted and keeps the same receipt.
        let mut context = Context {
            db: &mut db,
            job_id,
            name: PURGE_FILE,
            attempt: 2,
            max_attempts: 5,
            payload: json!({ "file_id": file }),
        };
        purge_file(&mut context).unwrap();
        assert_eq!(
            db.query_one(
                "SELECT octet_length(content) FROM column_files WHERE id=$1",
                &[&file]
            )
            .unwrap()
            .get::<_, i32>(0),
            0
        );
    }

    #[test]
    fn a_rolled_back_removal_leaves_neither_a_deletion_nor_a_job() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (board, item, column, file) = seed_file(&mut db);
        let mut tx = db.transaction().unwrap();
        store::remove_file(
            &mut tx,
            board,
            column,
            item,
            file,
            Uuid::new_v4(),
            true,
            store::RemoveColumnFile::new(2, 1),
        )
        .unwrap();
        queue_file_purge(&mut tx, file).unwrap();
        tx.rollback().unwrap();

        assert_eq!(
            db.query_one("SELECT count(*) FROM job_queue", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
        let mut tx = db.transaction().unwrap();
        assert_eq!(
            store::read_file(&mut tx, board, column, item, file).unwrap(),
            b"original"
        );
    }

    #[test]
    fn the_recurring_board_import_job_completes_a_queued_import() {
        use boardcraft_board::store::item_import::{
            self, ItemImportConfig, ItemImportDuplicates, ItemImportState,
        };

        let fixture = Fixture::new();
        let mut db = fixture.client();
        let board = BoardId::new(Uuid::new_v4()).unwrap();
        let item = ItemId::new(Uuid::new_v4()).unwrap();
        let mut seed = Board::new(board);
        seed.add_item(item, "Existing").unwrap();
        store::create_board(&mut db, &seed).unwrap();
        let actor = Uuid::new_v4();
        let import = Uuid::new_v4();
        let mut tx = db.transaction().unwrap();
        let uploaded = item_import::upload(
            &mut tx,
            board,
            actor,
            import,
            "items.csv",
            b"Item\nImported",
        )
        .unwrap();
        tx.commit().unwrap();
        let baseline = store::read_column_structure(&mut db, board)
            .unwrap()
            .board_revision;
        let mut tx = db.transaction().unwrap();
        let ready = item_import::validate(
            &mut tx,
            board,
            actor,
            import,
            uploaded.revision,
            ItemImportConfig {
                board_revision: baseline,
                group_id: None,
                header_row: 1,
                item_name_index: 0,
                duplicates: ItemImportDuplicates::Add,
                match_column_id: "$name".into(),
                columns: vec![],
            },
        )
        .unwrap();
        assert_eq!(ready.state, ItemImportState::Ready);
        let queued = item_import::queue(&mut tx, board, actor, import, ready.revision).unwrap();
        assert_eq!(queued.state, ItemImportState::Queued);
        tx.commit().unwrap();

        let mut context = Context {
            db: &mut db,
            job_id: Uuid::new_v4(),
            name: RUN_BOARD_IMPORTS,
            attempt: 1,
            max_attempts: 5,
            payload: json!({}),
        };
        run_board_imports(&mut context).unwrap();
        let completed =
            item_import::read(&mut db.transaction().unwrap(), board, actor, import, 1).unwrap();
        assert_eq!(completed.state, ItemImportState::Completed);
        assert_eq!(
            completed.receipt.as_ref().map(|receipt| receipt.added),
            Some(1)
        );
        assert_eq!(
            db.query_one(
                "SELECT count(*) FROM board_items WHERE board_id=$1",
                &[&board.as_uuid()]
            )
            .unwrap()
            .get::<_, i64>(0),
            2
        );
    }

    #[test]
    fn the_recurring_sweep_discovers_a_deleted_file_without_a_queue_row() {
        let fixture = Fixture::new();
        let mut db = fixture.client();
        let (board, item, column, file) = seed_file(&mut db);
        let mut tx = db.transaction().unwrap();
        store::remove_file(
            &mut tx,
            board,
            column,
            item,
            file,
            Uuid::new_v4(),
            true,
            store::RemoveColumnFile::new(2, 1),
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(
            db.query_one("SELECT count(*) FROM job_queue", &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );

        let mut context = Context {
            db: &mut db,
            job_id: Uuid::new_v4(),
            name: PURGE_DELETED_FILES,
            attempt: 1,
            max_attempts: 5,
            payload: json!({}),
        };
        purge_file(&mut context).unwrap();
        assert_eq!(
            db.query_one(
                "SELECT octet_length(content) FROM column_files WHERE id=$1",
                &[&file]
            )
            .unwrap()
            .get::<_, i32>(0),
            0
        );
    }
}
