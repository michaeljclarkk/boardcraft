use std::{
    thread,
    time::{Duration, SystemTime},
};

use boardcraft_jobs::{
    Context, JobError, JobState, NewJob, Worker, cancel, enqueue, get, list, list_recurring,
    register_recurring, store,
};
use postgres::{Client, Config, NoTls};
use serde_json::json;
use uuid::Uuid;

fn test_config() -> Config {
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable boardcraft test database");
    let config: Config = url.parse().expect("invalid PostgreSQL connection settings");
    assert!(
        config.get_dbname() == Some("boardcraft_test"),
        "expected explicit boardcraft_test database"
    );
    config
}

fn reconnect(config: &Config, schema: &str) -> Client {
    let mut client = config.connect(NoTls).unwrap();
    client
        .batch_execute(&format!("SET search_path TO {schema}"))
        .unwrap();
    client
}

struct Fixture {
    config: Config,
    schema: String,
}

impl Fixture {
    fn new() -> Self {
        let config = test_config();
        let schema = format!("jobs_{}", Uuid::new_v4().simple());
        let mut db = reconnect(&config, "public");
        db.batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path TO {schema}"
        ))
        .unwrap();
        store::migrate(&mut db).unwrap();
        db.batch_execute(
            "CREATE TABLE test_effects(
                 job_id uuid NOT NULL,
                 attempt integer NOT NULL
             )",
        )
        .unwrap();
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

fn record(context: &mut Context<'_>) -> Result<(), JobError> {
    context
        .db
        .execute(
            "INSERT INTO test_effects(job_id,attempt) VALUES($1,$2)",
            &[&context.job_id, &context.attempt],
        )
        .map_err(|error| JobError::retry(error.to_string()))?;
    Ok(())
}

fn flaky(context: &mut Context<'_>) -> Result<(), JobError> {
    let failures = context
        .payload
        .get("failures")
        .and_then(|value| value.as_u64())
        .unwrap_or(0) as i32;
    if context.attempt <= failures {
        return Err(JobError::retry("synthetic transient failure"));
    }
    record(context)
}

fn permanent(context: &mut Context<'_>) -> Result<(), JobError> {
    record(context)?;
    Err(JobError::permanent("synthetic permanent rejection"))
}

fn panicking(_: &mut Context<'_>) -> Result<(), JobError> {
    panic!("synthetic handler panic");
}

fn worker(client: Client) -> Worker {
    Worker::new(client).with_poll_interval(Duration::from_millis(50))
}

#[test]
fn a_queued_receipt_is_invisible_until_the_owning_transaction_commits() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let mut tx = db.transaction().unwrap();
    let job = NewJob::new("record");
    enqueue(&mut tx, &job).unwrap();
    assert_eq!(
        tx.query_one("SELECT count(*) FROM job_queue", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
    tx.rollback().unwrap();
    assert_eq!(
        db.query_one("SELECT count(*) FROM job_queue", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );

    let mut tx = db.transaction().unwrap();
    let committed = enqueue(&mut tx, &job).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        get(&mut db, committed).unwrap().unwrap().state,
        JobState::Queued
    );
}

#[test]
fn a_queued_job_survives_a_restart_and_runs_exactly_once() {
    let fixture = Fixture::new();
    let mut first_process = fixture.client();
    let id = enqueue(&mut first_process, &NewJob::new("record")).unwrap();
    drop(first_process);

    let mut restarted = worker(fixture.client()).register("record", record);
    let tick = restarted.run_once().unwrap();
    assert_eq!(tick.ran, 1);
    assert_eq!(
        get(restarted.client(), id).unwrap().unwrap().state,
        JobState::Succeeded
    );
    assert_eq!(
        restarted
            .client()
            .query_one("SELECT count(*) FROM test_effects", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );

    assert_eq!(restarted.run_once().unwrap().ran, 0);
    assert_eq!(
        restarted
            .client()
            .query_one("SELECT count(*) FROM test_effects", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn a_threaded_worker_resumes_without_another_enqueue() {
    let fixture = Fixture::new();
    let mut producer = fixture.client();
    let id = enqueue(&mut producer, &NewJob::new("record")).unwrap();
    drop(producer);

    let runner = worker(fixture.client()).register("record", record).spawn();
    let mut observer = fixture.client();
    let mut state = JobState::Queued;
    for _ in 0..100 {
        state = get(&mut observer, id).unwrap().unwrap().state;
        if state == JobState::Succeeded {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    drop(runner);
    assert_eq!(state, JobState::Succeeded);
}

#[test]
fn a_transient_failure_returns_to_the_queue_and_replays_safely() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(
        &mut db,
        &NewJob::new("flaky").payload(json!({ "failures": 1 })),
    )
    .unwrap();
    let mut worker = worker(fixture.client()).register("flaky", flaky);
    assert_eq!(worker.run_once().unwrap().ran, 1);

    let queued = get(worker.client(), id).unwrap().unwrap();
    assert_eq!((queued.state, queued.attempts), (JobState::Queued, 1));
    assert!(queued.last_error.as_deref().unwrap().contains("transient"));
    assert_eq!(
        worker
            .client()
            .query_one("SELECT count(*) FROM test_effects", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );

    // Move the retry due now instead of waiting for the one-minute backoff.
    worker
        .client()
        .execute(
            "UPDATE job_queue SET available_at=now() WHERE id=$1",
            &[&id],
        )
        .unwrap();
    assert_eq!(worker.run_once().unwrap().ran, 1);
    let succeeded = get(worker.client(), id).unwrap().unwrap();
    assert_eq!(
        (succeeded.state, succeeded.attempts),
        (JobState::Succeeded, 2)
    );
    assert_eq!(
        worker
            .client()
            .query_one("SELECT count(*) FROM test_effects", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn a_permanent_rejection_is_terminal_and_never_replays() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(&mut db, &NewJob::new("permanent")).unwrap();
    let mut worker = worker(fixture.client()).register("permanent", permanent);
    assert_eq!(worker.run_once().unwrap().ran, 1);
    let failed = get(worker.client(), id).unwrap().unwrap();
    assert_eq!((failed.state, failed.attempts), (JobState::Failed, 1));
    assert!(failed.last_error.as_deref().unwrap().contains("permanent"));

    assert_eq!(worker.run_once().unwrap().ran, 0);
    assert_eq!(
        worker
            .client()
            .query_one("SELECT count(*) FROM test_effects", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn the_last_automatic_attempt_is_terminal() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(
        &mut db,
        &NewJob::new("flaky")
            .max_attempts(1)
            .payload(json!({ "failures": 5 })),
    )
    .unwrap();
    let mut worker = worker(fixture.client()).register("flaky", flaky);
    assert_eq!(worker.run_once().unwrap().ran, 1);
    assert_eq!(
        get(worker.client(), id).unwrap().unwrap().state,
        JobState::Failed
    );
}

#[test]
fn a_cancelled_queued_job_never_runs() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(&mut db, &NewJob::new("record")).unwrap();
    assert!(cancel(&mut db, id).unwrap());
    assert!(!cancel(&mut db, id).unwrap());
    let mut worker = worker(fixture.client()).register("record", record);
    assert_eq!(worker.run_once().unwrap().ran, 0);
    assert_eq!(
        get(worker.client(), id).unwrap().unwrap().state,
        JobState::Cancelled
    );
    assert_eq!(
        worker
            .client()
            .query_one("SELECT count(*) FROM test_effects", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}

#[test]
fn two_workers_claim_different_rows_and_a_lost_lease_requeues() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let first = enqueue(&mut db, &NewJob::new("record")).unwrap();
    let second = enqueue(&mut db, &NewJob::new("record")).unwrap();
    let mut left = fixture.client();
    let mut right = fixture.client();
    let claimed_left = store::claim(&mut left, "left", Duration::from_secs(60))
        .unwrap()
        .unwrap();
    let claimed_right = store::claim(&mut right, "right", Duration::from_secs(60))
        .unwrap()
        .unwrap();
    assert_ne!(claimed_left.id, claimed_right.id);
    assert_eq!(
        [claimed_left.id, claimed_right.id]
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        2
    );
    assert_eq!(
        [first, second]
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        2
    );

    left.execute(
        "UPDATE job_queue SET lease_until=now()-interval '1 minute' WHERE id=$1",
        &[&claimed_left.id],
    )
    .unwrap();
    let (requeued, failed) = store::requeue_expired(&mut left).unwrap();
    assert_eq!((requeued, failed), (1, 0));
    let resumed = get(&mut left, claimed_left.id).unwrap().unwrap();
    assert_eq!(resumed.state, JobState::Queued);
    assert_eq!(resumed.attempts, 1);
    assert!(resumed.last_error.as_deref().unwrap().contains("stopped"));
}

#[test]
fn an_expired_last_attempt_fails_instead_of_looping() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(&mut db, &NewJob::new("record").max_attempts(1)).unwrap();
    let mut worker_client = fixture.client();
    let claim = store::claim(&mut worker_client, "lost", Duration::from_secs(60))
        .unwrap()
        .unwrap();
    assert_eq!(claim.id, id);
    worker_client
        .execute(
            "UPDATE job_queue SET lease_until=now()-interval '1 minute' WHERE id=$1",
            &[&id],
        )
        .unwrap();
    let (requeued, failed) = store::requeue_expired(&mut worker_client).unwrap();
    assert_eq!((requeued, failed), (0, 1));
    assert_eq!(
        get(&mut worker_client, id).unwrap().unwrap().state,
        JobState::Failed
    );
}

#[test]
fn a_handler_panic_becomes_a_retryable_failure() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(&mut db, &NewJob::new("panic")).unwrap();
    let mut worker = worker(fixture.client()).register("panic", panicking);
    assert_eq!(worker.run_once().unwrap().ran, 1);
    let job = get(worker.client(), id).unwrap().unwrap();
    assert_eq!(job.state, JobState::Queued);
    assert!(job.last_error.as_deref().unwrap().contains("panicked"));
}

#[test]
fn an_unknown_job_name_fails_without_being_lost() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let id = enqueue(&mut db, &NewJob::new("not-registered")).unwrap();
    let mut worker = worker(fixture.client());
    assert_eq!(worker.run_once().unwrap().ran, 1);
    let job = get(worker.client(), id).unwrap().unwrap();
    assert_eq!(job.state, JobState::Failed);
    assert!(job.last_error.as_deref().unwrap().contains("No handler"));
}

#[test]
fn an_idempotency_key_returns_the_same_receipt() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let job = NewJob::new("record").idempotency_key("purge-file:one");
    let first = enqueue(&mut db, &job).unwrap();
    let second = enqueue(&mut db, &job).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        db.query_one("SELECT count(*) FROM job_queue", &[])
            .unwrap()
            .get::<_, i64>(0),
        1
    );
}

#[test]
fn recurring_registration_is_idempotent_and_enqueues_one_due_run() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let now = SystemTime::now();
    register_recurring(&mut db, "purge-deleted-files", "* * * * *", now).unwrap();
    let registered = list_recurring(&mut db).unwrap();
    assert_eq!(registered.len(), 1);
    assert_eq!(registered[0].cron, "* * * * *");
    let due = registered[0].next_due_at;

    // A restart with the same expression keeps the existing due time.
    register_recurring(&mut db, "purge-deleted-files", "* * * * *", now).unwrap();
    assert_eq!(list_recurring(&mut db).unwrap()[0].next_due_at, due);

    db.execute(
        "UPDATE job_recurring SET next_due_at=now()-interval '1 minute' WHERE name=$1",
        &[&"purge-deleted-files"],
    )
    .unwrap();
    let enqueued = store::enqueue_due_recurring(&mut db, SystemTime::now()).unwrap();
    assert_eq!(enqueued.len(), 1);
    let job = get(&mut db, enqueued[0]).unwrap().unwrap();
    assert_eq!(
        (job.name.as_str(), job.state),
        ("purge-deleted-files", JobState::Queued)
    );
    let after = list_recurring(&mut db).unwrap().remove(0);
    assert!(after.next_due_at > SystemTime::now());
    assert!(after.last_enqueued_at.is_some());
    assert!(
        store::enqueue_due_recurring(&mut db, SystemTime::now())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_changed_cron_expression_recomputes_the_due_time() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let now = SystemTime::now();
    register_recurring(&mut db, "sweep", "0 9 * * *", now).unwrap();
    let first = list_recurring(&mut db).unwrap()[0].next_due_at;
    register_recurring(&mut db, "sweep", "*/5 * * * *", now).unwrap();
    let second = list_recurring(&mut db).unwrap()[0].next_due_at;
    assert_ne!(first, second);
}

#[test]
fn inspection_filters_state_and_returns_newest_first() {
    let fixture = Fixture::new();
    let mut db = fixture.client();
    let first = enqueue(&mut db, &NewJob::new("record")).unwrap();
    let _second = enqueue(&mut db, &NewJob::new("record")).unwrap();
    cancel(&mut db, first).unwrap();
    let all = list(&mut db, None, 10).unwrap();
    assert_eq!(all.len(), 2);
    let cancelled = list(&mut db, Some(JobState::Cancelled), 10).unwrap();
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].id, first);
}

#[test]
fn backoff_matches_the_policy_and_is_capped() {
    assert_eq!(store::backoff(1), Duration::from_secs(60));
    assert_eq!(store::backoff(2), Duration::from_secs(120));
    assert_eq!(store::backoff(3), Duration::from_secs(240));
    assert_eq!(store::backoff(4), Duration::from_secs(480));
    assert_eq!(store::backoff(20), Duration::from_secs(3_600));
}

#[test]
fn legacy_job_migration_metadata_is_renamed_without_replaying() {
    let config = test_config();
    let schema = format!("job_migration_rename_{}", Uuid::new_v4().simple());
    let mut db = reconnect(&config, "public");
    db.batch_execute(&format!(
        "CREATE SCHEMA {schema};
         SET search_path TO {schema};
         CREATE TABLE rustday_jobs_migrations(version integer PRIMARY KEY);
         INSERT INTO rustday_jobs_migrations VALUES (1)"
    ))
    .unwrap();
    store::migrate(&mut db).unwrap();
    let (old, current): (Option<String>, Option<String>) = db
        .query_one(
            "SELECT to_regclass('rustday_jobs_migrations')::text,
                    to_regclass('boardcraft_jobs_migrations')::text",
            &[],
        )
        .map(|row| (row.get(0), row.get(1)))
        .unwrap();
    assert_eq!(old, None);
    assert_eq!(current.as_deref(), Some("boardcraft_jobs_migrations"));
    let retained: bool = db
        .query_one(
            "SELECT EXISTS(SELECT 1 FROM boardcraft_jobs_migrations WHERE version = 1)",
            &[],
        )
        .unwrap()
        .get(0);
    assert!(retained, "version 1 remains recorded after the rename");
    db.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .unwrap();
}
