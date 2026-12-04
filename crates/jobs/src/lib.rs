//! Durable background jobs: the Hangfire equivalent.
//!
//! Work is enqueued in the owning transaction, then a worker claims it with
//! `FOR UPDATE SKIP LOCKED`, records attempts and leases, retries with bounded
//! exponential backoff and leaves an inspectable receipt. Recurring definitions
//! are durable (`AddOrUpdate`) and a restart resumes queued work.

pub mod cron;
pub mod store;
mod worker;

pub use cron::Cron;
pub use store::{
    ClaimedJob, Error, Job, JobState, NewJob, RecurringJob, cancel, enqueue, get, list,
    list_recurring, migrate, register_recurring,
};
pub use worker::{Context, Handler, JobError, Runner, Tick, Worker};
