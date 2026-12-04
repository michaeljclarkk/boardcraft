---
id: jobs
name: Durable jobs
order: 11
percent: 50
code: crates/jobs
---
# Durable jobs

Background scheduling that survives restart: the Hangfire equivalent. Enqueue only after the owning transaction commits, and make retries safe.

## Workflows

- [x] Enqueue work with a committed change
- [x] Run it after restart
- [ ] Retry a failure without replaying the effect twice
- [ ] Inspect and cancel a queued job

## Notes

The engine is deliberately in-repo rather than `apalis`/`apalis-postgres`: the host is a synchronous `postgres`/`tiny_http` server, so apalis would add a second async runtime, SQLx and a separate migration/monitoring surface while still leaving the Hangfire recurring registry and after-commit enqueue to write. The queue is instead one PostgreSQL schema used by the existing connection style.

`crates/jobs` now owns the durable queue, recurring registry, worker, leases, bounded exponential retry and inspection API. Migration `crates/jobs/migrations/0001_jobs.sql` creates `job_queue` and `job_recurring`; board migration `0062_file_purge.sql` lets a hidden file keep its accepted metadata while its bytes are emptied. The persistent application starts one worker on its own PostgreSQL connection in `Host::start_application`.

The ported reference work is the `purge-deleted-files` recurring sweep plus the `purge-file` fire-and-forget receipt. A Files-column removal inserts the purge receipt inside the accepted delete transaction; the recurring sweep also discovers deleted files whose enqueue was lost with a stopped process. Both paths only clear an already-hidden body and record `content_purged_at`, so replay is safe.

Live evidence, 2026-12-04, persistent Review board `9556925d-ab54-4ad5-b093-a1356a437836`:

- Deleting `jobs-fixture.txt` through the GraphQL `removeBoardColumnFile` mutation committed a `purge-file` row and the worker completed it: state `succeeded`, one attempt, `octet_length(content)=0`, `content_purged_at` set, accepted `size=8` and name retained.
- The recurring `purge-deleted-files` row ran at startup and completed.
- The server was stopped with queued work present (`purge-file`, state `queued`, attempts 0, file bytes 10). After restart the same row ran once: state `succeeded`, one attempt, bytes 0, purge receipt set.

Focused checks: `cargo test -p boardcraft-jobs` ran 6 cron checks and 16 PostgreSQL queue/retry/restart/cancel checks, all passing. `cargo test -p boardcraft-mobile-edit-host --lib job_workers::` ran 3 file-purge checks, all passing. Retry and cancel are covered by those tests but were not induced in the live server; the reference exposes no Jobs screen or Hangfire dashboard, so no product UI was added.

Remaining reference job bodies are blocked on their own areas, not on this engine: `DeliverNotifications` (notification delivery model), `RunCsvImports`/`RunMondayCaptures`/`ResolveMondayImportSets` (imports and captures), `PublishScheduledPosts` (conversations and scheduled updates), `ProcessAircallReceipts` (Aircall integration) and `SidekickSweep` (Sidekick AI). Fire-and-forget producers `RunAccountExport` and `SidekickWorker` are blocked the same way.
