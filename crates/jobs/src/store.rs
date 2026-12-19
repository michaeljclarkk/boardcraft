//! PostgreSQL-backed queue and recurring registry. Every mutation is a single
//! statement or one transaction so a crash cannot leave a receipt behind the
//! accepted work it describes.

use std::{
    fmt,
    time::{Duration, SystemTime},
};

use postgres::{Client, GenericClient, Row};
use serde_json::Value;
use uuid::Uuid;

use crate::cron::Cron;
use crate::worker::JobError;

const COLUMNS: &str = "id,name,payload,state,attempts,max_attempts,available_at,\
     lease_until,lease_owner,last_error,idempotency_key,created_at,updated_at,completed_at";
const RECURRING_COLUMNS: &str =
    "name,cron,next_due_at,last_enqueued_at,last_error,created_at,updated_at";

#[derive(Debug)]
pub enum Error {
    Database(postgres::Error),
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "job database error: {error}"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<postgres::Error> for Error {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Apply the queue schema. The advisory lock and the version row commit with
/// the schema so two processes cannot race the same migration. The legacy
/// migration table is renamed in place to retain its applied versions.
pub fn migrate(client: &mut Client) -> Result<()> {
    let mut tx = client.transaction()?;
    tx.batch_execute(
        "SELECT pg_advisory_xact_lock(hashtext('boardcraft.jobs.migrations'));
         DO $$
         BEGIN
             IF to_regclass('rustday_jobs_migrations') IS NOT NULL THEN
                 IF to_regclass('boardcraft_jobs_migrations') IS NULL THEN
                     ALTER TABLE rustday_jobs_migrations RENAME TO boardcraft_jobs_migrations;
                 ELSE
                     INSERT INTO boardcraft_jobs_migrations
                         SELECT version FROM rustday_jobs_migrations
                         ON CONFLICT (version) DO NOTHING;
                     DROP TABLE rustday_jobs_migrations;
                 END IF;
             END IF;
         END $$;
         CREATE TABLE IF NOT EXISTS boardcraft_jobs_migrations (version integer PRIMARY KEY)",
    )?;
    if tx
        .query_opt(
            "SELECT version FROM boardcraft_jobs_migrations WHERE version = 1",
            &[],
        )?
        .is_none()
    {
        tx.batch_execute(include_str!("../migrations/0001_jobs.sql"))?;
        tx.execute("INSERT INTO boardcraft_jobs_migrations VALUES (1)", &[])?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Queued,
        }
    }
}

impl fmt::Display for JobState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: Uuid,
    pub name: String,
    pub payload: Value,
    pub state: JobState,
    pub attempts: i32,
    pub max_attempts: i32,
    pub available_at: SystemTime,
    pub lease_until: Option<SystemTime>,
    pub lease_owner: Option<String>,
    pub last_error: Option<String>,
    pub idempotency_key: Option<String>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
    pub completed_at: Option<SystemTime>,
}

/// A queued job. `idempotency_key` makes a producer safe to retry: the second
/// insert returns the first identity instead of a duplicate queue row.
#[derive(Clone, Debug)]
pub struct NewJob {
    pub name: String,
    pub payload: Value,
    pub max_attempts: i32,
    pub available_at: Option<SystemTime>,
    pub idempotency_key: Option<String>,
}

impl NewJob {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            payload: Value::Object(Default::default()),
            max_attempts: 5,
            available_at: None,
            idempotency_key: None,
        }
    }

    pub fn payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }

    pub fn max_attempts(mut self, attempts: i32) -> Self {
        self.max_attempts = attempts;
        self
    }

    pub fn available_at(mut self, at: SystemTime) -> Self {
        self.available_at = Some(at);
        self
    }

    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }
}

/// Insert within the caller's transaction. The row is invisible until that
/// transaction commits, so accepted work and its receipt roll back together.
pub fn enqueue(db: &mut impl GenericClient, job: &NewJob) -> Result<Uuid> {
    let name = job.name.trim();
    if name.is_empty() || name.encode_utf16().count() > 120 {
        return Err(Error::Invalid(
            "a durable job needs a name of 1 to 120 characters".into(),
        ));
    }
    if !(1..=100).contains(&job.max_attempts) {
        return Err(Error::Invalid(
            "a durable job needs 1 to 100 attempts".into(),
        ));
    }
    let row = db.query_one(
        "INSERT INTO job_queue(id,name,payload,state,attempts,max_attempts,available_at,idempotency_key)
         VALUES($1,$2,$3,'queued',0,$4,COALESCE($5, now()),$6)
         ON CONFLICT (idempotency_key) DO UPDATE SET name=job_queue.name
         RETURNING id",
        &[
            &Uuid::new_v4(),
            &name,
            &job.payload,
            &job.max_attempts,
            &job.available_at,
            &job.idempotency_key,
        ],
    )?;
    Ok(row.get(0))
}

/// A queued job can be cancelled. Running work is not interrupted: the handler
/// owns its transaction and a half-applied effect cannot be safely unwound.
pub fn cancel(db: &mut impl GenericClient, id: Uuid) -> Result<bool> {
    Ok(db.execute(
        "UPDATE job_queue SET state='cancelled', completed_at=now(), updated_at=now()
         WHERE id=$1 AND state='queued'",
        &[&id],
    )? == 1)
}

pub fn get(db: &mut impl GenericClient, id: Uuid) -> Result<Option<Job>> {
    Ok(db
        .query_opt(
            &format!("SELECT {COLUMNS} FROM job_queue WHERE id=$1"),
            &[&id],
        )?
        .map(job))
}

/// Newest first. `state` filters the inspection list when supplied.
pub fn list(db: &mut impl GenericClient, state: Option<JobState>, limit: i64) -> Result<Vec<Job>> {
    let limit = limit.clamp(1, 500);
    let state = state.map(JobState::as_str);
    Ok(db
        .query(
            &format!(
                "SELECT {COLUMNS} FROM job_queue
                 WHERE ($1::text IS NULL OR state=$1)
                 ORDER BY created_at DESC, id DESC LIMIT $2"
            ),
            &[&state, &limit],
        )?
        .into_iter()
        .map(job)
        .collect())
}

#[derive(Clone, Debug)]
pub struct ClaimedJob {
    pub id: Uuid,
    pub name: String,
    pub payload: Value,
    pub attempt: i32,
    pub max_attempts: i32,
}

/// Claim one due row with `FOR UPDATE SKIP LOCKED`. Concurrent workers skip a
/// row another worker owns instead of running it twice.
pub fn claim(
    db: &mut impl GenericClient,
    owner: &str,
    lease: Duration,
) -> Result<Option<ClaimedJob>> {
    Ok(db
        .query_opt(
            "WITH due AS (
                 SELECT id FROM job_queue
                 WHERE state='queued' AND available_at <= now()
                 ORDER BY available_at, id
                 LIMIT 1
                 FOR UPDATE SKIP LOCKED
             )
             UPDATE job_queue q
             SET state='running', attempts=q.attempts+1, lease_owner=$1,
                 lease_until=now()+make_interval(secs => $2::double precision),
                 updated_at=now()
             FROM due WHERE q.id=due.id
             RETURNING q.id,q.name,q.payload,q.attempts,q.max_attempts",
            &[&owner, &lease.as_secs_f64()],
        )?
        .map(|row| ClaimedJob {
            id: row.get(0),
            name: row.get(1),
            payload: row.get(2),
            attempt: row.get(3),
            max_attempts: row.get(4),
        }))
}

/// Record the accepted effect. A lost lease returns false: the receipt was
/// already handed to another worker, so the handler must be replay-safe.
pub fn complete(db: &mut impl GenericClient, claim: &ClaimedJob, owner: &str) -> Result<bool> {
    Ok(db.execute(
        "UPDATE job_queue
         SET state='succeeded', lease_owner=NULL, lease_until=NULL, last_error=NULL,
             completed_at=now(), updated_at=now()
         WHERE id=$1 AND state='running' AND lease_owner=$2",
        &[&claim.id, &owner],
    )? == 1)
}

/// Mark a failed attempt. Retryable work returns to `queued` after the
/// exponential delay; a permanent rejection or the last attempt is terminal.
pub fn fail(
    db: &mut impl GenericClient,
    claim: &ClaimedJob,
    owner: &str,
    error: &JobError,
) -> Result<bool> {
    let retrying = error.is_retryable() && claim.attempt < claim.max_attempts;
    let changed = if retrying {
        db.execute(
            "UPDATE job_queue
             SET state='queued', available_at=now()+make_interval(secs => $3::double precision),
                 lease_owner=NULL, lease_until=NULL, last_error=$4, updated_at=now()
             WHERE id=$1 AND state='running' AND lease_owner=$2",
            &[
                &claim.id,
                &owner,
                &backoff(claim.attempt).as_secs_f64(),
                &error.message(),
            ],
        )?
    } else {
        db.execute(
            "UPDATE job_queue
             SET state='failed', lease_owner=NULL, lease_until=NULL, last_error=$3,
                 completed_at=now(), updated_at=now()
             WHERE id=$1 AND state='running' AND lease_owner=$2",
            &[&claim.id, &owner, &error.message()],
        )?
    };
    Ok(changed == 1)
}

/// A process that stopped mid-job leaves a running row. Its lease is returned
/// to the queue, or failed when the attempt budget is already spent.
pub fn requeue_expired(db: &mut impl GenericClient) -> Result<(usize, usize)> {
    let failed = db.execute(
        "UPDATE job_queue
         SET state='failed', lease_owner=NULL, lease_until=NULL,
             last_error=COALESCE(last_error, 'The worker stopped before the job finished and its automatic attempts were spent.'),
             completed_at=now(), updated_at=now()
         WHERE state='running' AND lease_until < now() AND attempts >= max_attempts",
        &[],
    )?;
    let requeued = db.execute(
        "UPDATE job_queue
         SET state='queued', available_at=now(), lease_owner=NULL, lease_until=NULL,
             last_error=COALESCE(last_error, 'The worker stopped before the job finished.'),
             updated_at=now()
         WHERE state='running' AND lease_until < now()",
        &[],
    )?;
    Ok((requeued as usize, failed as usize))
}

/// Hangfire retries after 1, 2, 4, 8 minutes for the first four automatic
/// attempts, then gives up on the fifth.
pub fn backoff(attempt: i32) -> Duration {
    let exponent = attempt.clamp(1, 10) as u32 - 1;
    Duration::from_secs(60 * 2_u64.pow(exponent)).min(Duration::from_secs(60 * 60))
}

/// Idempotent `AddOrUpdate`. An unchanged expression keeps the current due
/// time, so a restart does not re-run work that was already scheduled.
pub fn register_recurring(
    db: &mut impl GenericClient,
    name: &str,
    expression: &str,
    now: SystemTime,
) -> Result<()> {
    let trim = name.trim();
    if trim.is_empty() || trim.encode_utf16().count() > 120 {
        return Err(Error::Invalid(
            "a recurring job needs a name of 1 to 120 characters".into(),
        ));
    }
    let cron = Cron::parse(expression).map_err(Error::Invalid)?;
    let next = cron
        .next_after(now)
        .ok_or_else(|| Error::Invalid(format!("cron expression '{expression}' never occurs")))?;
    db.execute(
        "INSERT INTO job_recurring(name,cron,next_due_at) VALUES($1,$2,$3)
         ON CONFLICT (name) DO UPDATE SET
             next_due_at = CASE WHEN job_recurring.cron = EXCLUDED.cron
                                THEN job_recurring.next_due_at
                                ELSE EXCLUDED.next_due_at END,
             cron = EXCLUDED.cron,
             updated_at = now()",
        &[&trim, &cron.expression(), &next],
    )?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct RecurringJob {
    pub name: String,
    pub cron: String,
    pub next_due_at: SystemTime,
    pub last_enqueued_at: Option<SystemTime>,
    pub last_error: Option<String>,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

pub fn list_recurring(db: &mut impl GenericClient) -> Result<Vec<RecurringJob>> {
    Ok(db
        .query(
            &format!("SELECT {RECURRING_COLUMNS} FROM job_recurring ORDER BY name"),
            &[],
        )?
        .into_iter()
        .map(|row| RecurringJob {
            name: row.get(0),
            cron: row.get(1),
            next_due_at: row.get(2),
            last_enqueued_at: row.get(3),
            last_error: row.get(4),
            created_at: row.get(5),
            updated_at: row.get(6),
        })
        .collect())
}

/// Insert every due recurring queue row and advance its schedule in one
/// transaction. A restart runs missed work once, not once per missed minute.
pub fn enqueue_due_recurring(db: &mut Client, now: SystemTime) -> Result<Vec<Uuid>> {
    let mut tx = db.transaction()?;
    let due = tx.query(
        "SELECT name,cron,next_due_at FROM job_recurring
         WHERE next_due_at <= $1
         ORDER BY next_due_at, name
         FOR UPDATE SKIP LOCKED",
        &[&now],
    )?;
    let mut inserted = Vec::new();
    for row in due {
        let name: String = row.get(0);
        let expression: String = row.get(1);
        let scheduled: SystemTime = row.get(2);
        let cron = match Cron::parse(&expression) {
            Ok(cron) => cron,
            Err(error) => {
                tx.execute(
                    "UPDATE job_recurring
                     SET last_error=$2, next_due_at=now()+interval '1 day', updated_at=now()
                     WHERE name=$1",
                    &[&name, &error],
                )?;
                continue;
            }
        };
        let due_seconds = scheduled
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let job = NewJob::new(&name).idempotency_key(format!("recurring:{name}:{due_seconds}"));
        inserted.push(enqueue(&mut tx, &job)?);
        let next = cron.next_after(now).ok_or_else(|| {
            Error::Invalid(format!("cron expression '{expression}' never occurs"))
        })?;
        tx.execute(
            "UPDATE job_recurring
             SET next_due_at=$2, last_enqueued_at=$3, last_error=NULL, updated_at=now()
             WHERE name=$1",
            &[&name, &next, &now],
        )?;
    }
    tx.commit()?;
    Ok(inserted)
}

fn job(row: Row) -> Job {
    let state: String = row.get(3);
    Job {
        id: row.get(0),
        name: row.get(1),
        payload: row.get(2),
        state: JobState::parse(&state),
        attempts: row.get(4),
        max_attempts: row.get(5),
        available_at: row.get(6),
        lease_until: row.get(7),
        lease_owner: row.get(8),
        last_error: row.get(9),
        idempotency_key: row.get(10),
        created_at: row.get(11),
        updated_at: row.get(12),
        completed_at: row.get(13),
    }
}
