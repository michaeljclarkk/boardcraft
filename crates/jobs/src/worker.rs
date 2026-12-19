//! Claiming, executing, retrying and stopping durable work. Handlers receive
//! their own database connection and payload; the queue owns attempts, leases,
//! backoff and the terminal receipt.

use std::{
    any::Any,
    collections::HashMap,
    fmt,
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use postgres::Client;
use serde_json::Value;
use uuid::Uuid;

use crate::store::{self, ClaimedJob, Error};

const DEFAULT_POLL: Duration = Duration::from_secs(1);
const LEASE: Duration = Duration::from_secs(10 * 60);
const MAX_JOBS_PER_TICK: usize = 16;

#[derive(Clone, Debug)]
pub struct JobError {
    message: String,
    retryable: bool,
}

impl JobError {
    pub fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }

    pub fn is_retryable(&self) -> bool {
        self.retryable
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for JobError {}

impl From<postgres::Error> for JobError {
    fn from(error: postgres::Error) -> Self {
        Self::retry(format!("The durable job database failed: {error}"))
    }
}

/// The accepted input for one attempt. `db` is the worker's connection; a
/// handler starts its own transaction so its effect commits with its receipt
/// or not at all.
pub struct Context<'a> {
    pub db: &'a mut Client,
    pub job_id: Uuid,
    pub name: &'a str,
    pub attempt: i32,
    pub max_attempts: i32,
    pub payload: Value,
}

pub type Handler = Box<dyn Fn(&mut Context<'_>) -> Result<(), JobError> + Send>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    pub ran: usize,
    pub requeued: usize,
    pub failed: usize,
    pub enqueued: usize,
}

pub struct Worker {
    client: Client,
    owner: String,
    handlers: HashMap<String, Handler>,
    poll: Duration,
    lease: Duration,
}

impl Worker {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            owner: format!("boardcraft-jobs:{}", Uuid::new_v4()),
            handlers: HashMap::new(),
            poll: DEFAULT_POLL,
            lease: LEASE,
        }
    }

    pub fn with_owner(mut self, owner: impl Into<String>) -> Self {
        self.owner = owner.into();
        self
    }

    pub fn with_poll_interval(mut self, poll: Duration) -> Self {
        self.poll = poll;
        self
    }

    pub fn register(
        mut self,
        name: impl Into<String>,
        handler: impl Fn(&mut Context<'_>) -> Result<(), JobError> + Send + 'static,
    ) -> Self {
        self.handlers.insert(name.into(), Box::new(handler));
        self
    }

    /// Idempotent registration at process start; the same expression keeps its
    /// already-computed due time.
    pub fn register_recurring(self, name: &str, expression: &str) -> Result<Self, Error> {
        let mut worker = self;
        store::register_recurring(&mut worker.client, name, expression, SystemTime::now())?;
        Ok(worker)
    }

    pub fn client(&mut self) -> &mut Client {
        &mut self.client
    }

    /// One deterministic scheduler pass. Tests call this directly; the running
    /// process calls it from its own thread.
    pub fn run_once(&mut self) -> Result<Tick, Error> {
        let (requeued, failed) = store::requeue_expired(&mut self.client)?;
        let enqueued = store::enqueue_due_recurring(&mut self.client, SystemTime::now())?;
        let mut ran = 0;
        for _ in 0..MAX_JOBS_PER_TICK {
            let Some(claim) = store::claim(&mut self.client, &self.owner, self.lease)? else {
                break;
            };
            self.run_claim(claim)?;
            ran += 1;
        }
        Ok(Tick {
            ran,
            requeued,
            failed,
            enqueued: enqueued.len(),
        })
    }

    fn run_claim(&mut self, claim: ClaimedJob) -> Result<(), Error> {
        let outcome = match self.handlers.get(&claim.name) {
            Some(handler) => {
                let mut context = Context {
                    db: &mut self.client,
                    job_id: claim.id,
                    name: &claim.name,
                    attempt: claim.attempt,
                    max_attempts: claim.max_attempts,
                    payload: claim.payload.clone(),
                };
                match std::panic::catch_unwind(AssertUnwindSafe(|| handler(&mut context))) {
                    Ok(result) => result,
                    Err(panic) => Err(JobError::retry(format!(
                        "The job panicked: {}",
                        panic_message(&panic)
                    ))),
                }
            }
            None => Err(JobError::permanent(format!(
                "No handler is registered for '{}'.",
                claim.name
            ))),
        };
        match outcome {
            Ok(()) => {
                if !store::complete(&mut self.client, &claim, &self.owner)? {
                    log::warn!(
                        "durable job {} finished after its lease was handed to another worker",
                        claim.id
                    );
                }
            }
            Err(error) => {
                if !store::fail(&mut self.client, &claim, &self.owner, &error)? {
                    log::warn!(
                        "durable job {} failed after its lease was handed to another worker",
                        claim.id
                    );
                }
            }
        }
        Ok(())
    }

    /// Run on a dedicated thread until the returned runner is dropped.
    pub fn spawn(mut self) -> Runner {
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        let poll = self.poll;
        let handle = thread::spawn(move || {
            while !signal.load(Ordering::Relaxed) {
                match self.run_once() {
                    Ok(tick) if tick.ran > 0 => continue,
                    Ok(_) => {}
                    Err(error) => log::error!("durable jobs pass failed: {error}"),
                }
                let resume = Instant::now() + poll;
                while Instant::now() < resume && !signal.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        });
        Runner {
            stop,
            handle: Some(handle),
        }
    }
}

/// Drops stop the worker thread and wait for its current job to finish.
pub struct Runner {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn panic_message(payload: &Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".into()
    }
}
