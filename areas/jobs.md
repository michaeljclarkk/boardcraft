---
id: jobs
name: Durable jobs
order: 11
percent: 100
code: crates/jobs
---
# Durable jobs

Background scheduling that survives restart: the Hangfire equivalent. Enqueue only after the owning transaction commits, and make retries safe.

## Workflows

- [x] Enqueue work with a committed change
- [x] Run it after restart
- [x] Retry a failure without replaying the effect twice
- [x] Inspect and cancel a queued job

Inspection and cancellation are the engine's `get`/`list`/`cancel` API and PostgreSQL checks, not a product screen: the reference exposes no Jobs screen or Hangfire dashboard.

## Notes

The engine is deliberately in-repo rather than `apalis`/`apalis-postgres`: the host is a synchronous `postgres`/`tiny_http` server, so apalis would add a second async runtime, SQLx and a separate migration/monitoring surface while still leaving the Hangfire recurring registry and after-commit enqueue to write. The queue is instead one PostgreSQL schema used by the existing connection style.

`crates/jobs` now owns the durable queue, recurring registry, worker, leases, bounded exponential retry and inspection API. Migration `crates/jobs/migrations/0001_jobs.sql` creates `job_queue` and `job_recurring`; board migration `0062_file_purge.sql` lets a hidden file keep its accepted metadata while its bytes are emptied. The persistent application starts one worker on its own PostgreSQL connection in `Host::start_application`.

The ported reference work is the `purge-deleted-files` recurring sweep plus the `purge-file` fire-and-forget receipt. A Files-column removal inserts the purge receipt inside the accepted delete transaction; the recurring sweep also discovers deleted files whose enqueue was lost with a stopped process. Both paths only clear an already-hidden body and record `content_purged_at`, so replay is safe.

Live evidence, 2026-12-04, persistent Review board `9556925d-ab54-4ad5-b093-a1356a437836`:

- Deleting `jobs-fixture.txt` through the GraphQL `removeBoardColumnFile` mutation committed a `purge-file` row and the worker completed it: state `succeeded`, one attempt, `octet_length(content)=0`, `content_purged_at` set, accepted `size=8` and name retained.
- The recurring `purge-deleted-files` row ran at startup and completed.
- The server was stopped with queued work present (`purge-file`, state `queued`, attempts 0, file bytes 10). After restart the same row ran once: state `succeeded`, one attempt, bytes 0, purge receipt set.

The `run-board-imports` recurring sweep is also ported. Board migration `0064_item_import_leases.sql` moves existing completed rows to state 5 and adds `Queued`/`Running`/`Failed`, `lease_id`, `lease_until`, `progress_stage` and `processed_rows`. The GraphQL apply accepts the ready import into `Queued` in the owner transaction, commits it, then nudges the same claim/process path; a failed nudge leaves the queue for the recurring worker. The worker claims `Queued` or an expired `Running` row with `FOR UPDATE SKIP LOCKED`, commits a two-minute lease, applies the existing atomic mapping in one transaction and records `Completed` or a terminal `Failed` error; a user re-review can queue it again. The existing synchronous `apply_now` remains for direct store checks, while tests and the worker exercise the claim/lease path.

Live evidence for imports, same date, on a scratch private board removed afterwards:

- The first import uploaded and validated to `READY`, applied through the GraphQL mutation and returned `COMPLETED`, revision 5, receipt added 2. PostgreSQL showed state 5, `progress_stage='Complete'`, `processed_rows=2`, no lease, and two items `Alpha`/`Beta`.
- The second import was uploaded and validated, the server was stopped, its row was moved to `Queued`, then the server restarted. The recurring `run-board-imports` job claimed and completed it without an API request: state 5, revision 5, receipt added 2, four board items total (`Alpha`, `Beta`, `Gamma`, `Delta`). Two `run-board-imports` queue receipts succeeded.
- The scratch board and both imports were deleted; the Review board was untouched.

The `deliver-local-notifications` recurring sweep is also ported. Automation `Notify` actions now write a `notification_deliveries` intent inside the item transaction (board migration `0063_notification_deliveries.sql`) instead of inserting an inbox row directly. The job claims one due receipt with `FOR UPDATE SKIP LOCKED`, reads the recipient's category/master preferences and current board/item access, then inserts one inbox row whose id and `delivery_id` are the receipt id. A lost grant or an opted-out category records `suppressed`; an email request records `not_configured` and still delivers in-app because this build has no mail sender. Failures keep the reference's bounded `1, 2, 4, 8` minute retry and terminal fifth attempt. The inbox carries `delivery_id`, `email_status` and `push_eligible`; host migration `0010_notification_deliveries.sql` adds those columns and widens the kind check to the reference's seven kinds.

Live evidence for delivery, same date and board:

- Renaming `Review artwork` through GraphQL `saveItem` created a pending `automation` delivery for the rule creator and left the inbox unchanged at 3 rows. At the next `deliver-local-notifications` minute the receipt became `delivered`, attempts 1, and the inbox gained one row whose id and `delivery_id` are the receipt id, `email_status=not_requested`, `push_eligible=true`; `notificationInbox` returned it first with the rule's title.
- A second rule addressed a member with no workspace membership or board subscription. Its receipt became `suppressed` with no inbox row while the creator's receipt delivered. Both test rules and their fixture receipts were removed and the item title restored afterwards.
- Retry is covered by PostgreSQL checks (one failed inbox insert, then a forced due time and a successful second attempt without a duplicate row), not induced in the live server.

Focused checks: `cargo test -p boardcraft-jobs` ran 6 cron checks and 16 PostgreSQL queue/retry/restart/cancel checks. `cargo test -p boardcraft-mobile-edit-host --lib notification_delivery::` ran 6 delivery checks covering allowed delivery, replay, lost grant, category opt-out, email-enabled in-app delivery, failure recovery, idempotency and backoff. `cargo test -p boardcraft-mobile-edit-host --lib job_workers::` ran 4 checks, including the recurring board-import job completing a queued import. The four item-import checks cover queue/claim/lease/reclaim, stale-board failure and re-review retry; the GraphQL import add/update check passes through queue and nudge, and the two shared UI import checks pass. The board automation/button/date suite and the loopback automation route check pass after the producer change. The reference exposes no Jobs screen or Hangfire dashboard, so no product UI was added.

All reference job bodies are now accounted for. `ProcessAircallReceipts` is excluded by owner direction; every other recurring body has a registered handler. The owner's renamed "pal" (formerly Sidekick) sweep and turn worker are ported below. Full pal assistant parity (chat screen, provider setup/OAuth, tool calls, mentions, publishing) remains the pal area's work, not the jobs engine's.

## Pal turns

Host migration `0012_pal_turns.sql` adds `pal_chats`, `pal_turns` and `pal_messages`. `run-sidekick-turns` is the recurring sweep: it fails a `running` turn whose five-minute execution deadline passed with `INTERRUPTED` and the reference message, then enqueues every `queued` turn as a `pal-turn` job with a per-turn idempotency key. `pal-turn` claims one queued turn (state `running`, execution id, five-minute deadline), loads a bounded 100,000-character/50-message context, calls the configured OpenAI-compatible provider with a 120-second timeout and bounded response, and appends the assistant message only when the stored execution id still owns the turn. A late reply after an interruption is discarded. Provider absence records `KEY_REQUIRED` on the turn; provider HTTP/response failures record `PROVIDER_HTTP`/`PROVIDER_RESPONSE`; only a database failure escapes to the durable job retry.

The GraphQL `startPalTurn` mutation writes the chat, turn and user message and enqueues `pal-turn` in one transaction; `palChat` and `palTurn` read the transcript and state. Four PostgreSQL checks pass: sweep interruption/enqueue, provider success and fencing, late-reply discard, and `KEY_REQUIRED`.

Live evidence, 2026-12-05, against a local OpenAI-compatible provider: `startPalTurn` returned `queued`; the worker completed the turn and `palChat` returned the user prompt and `Pal live reply: the durable worker called the provider.`. A second turn inserted directly as `queued` with no job was recovered by the recurring `run-sidekick-turns` sweep, which enqueued `pal-turn:<id>`; the worker completed it with one attempt and the same assistant reply. PostgreSQL showed both `run-sidekick-turns` receipts succeeded and the turn `state=completed`.


## Monday captures and import sets

Migration `0065_monday_imports.sql` extends `board_item_imports` with format, source/destination Monday identities, archive path/hash, capture counts, warnings, processed post/file counts, Monday import-set linkage and the reference's `CaptureQueued`/`Capturing`/`CapturePausing`/`CapturePaused` states (8–11), moving the old failed value to 7. The same two-minute claim/lease path is reused.

`capture-monday-boards` is registered in `crates/mobile-edit-host/src/job_workers.rs`. The capture engine (`crates/mobile-edit-host/src/monday_capture.rs`) parses only HTTPS `*.monday.com/boards/<numeric>` URLs, reads `MONDAY-API-TOKEN` from process environment or the ignored checkout `.env`, calls the GraphQL API with the raw token and `API-Version`, retries 429/5xx with a bounded backoff, bounds the request count and response size, and writes private response checkpoints so a restart reuses verified pages. It captures board metadata, groups, columns, the item cursor pages (parents and subitems), item column values, board updates and people, then writes `source.zip` with a SHA-256 receipt. Progress is renewed from the worker every two seconds; a pause is acknowledged only at that safe checkpoint.

`connect-selected-monday-boards` uses `monday_import_sets` memberships on the same table. `begin_set` persists a root plus up to 25 related members in one transaction; `resolve_sets` only resolves a set after every member is terminal, records an attention reason for any failed/cancelled member, and is idempotent.

The snapshot importer (`crates/board/src/store/monday.rs`) verifies the archive digest, creates groups/columns/items directly on a new board, maps text/long text/status/number/checkbox/date/link/email/phone/hour/country/week/location/timeline/tags values through the existing typed `save_cell` rules, and publishes the board plus its workspace policy in the same claim transaction. Files are attached when their bytes were captured. Unsupported or unavailable source types are preserved as text/metadata and reported in warnings; people and full conversations are not yet projected as local identities/posts.

Live evidence, 2026-12-05: a capture of the owner-authorised source board completed with 6,069 items, 9,270 board updates and a verified `source.zip`. A second run resumed from all 127 saved checkpoints without another source request and reached `uploaded`; the declared `items_count` was stale, so the coverage records `6,069/3,196` as a limited warning rather than discarding captured content. `importMondaySnapshot` then published a board with 17 groups, 36 columns, 6,069 items and 24,775 cells; a second publication into a workspace produced a `board_policies` row. PostgreSQL checks cover claim/lease, pause/resume, archive verification, publication, set resolution and attention.

## Scheduled updates

Host migration `0011_scheduled_updates.sql` adds `scheduled_updates` (durable intent) and `item_updates` (published update). `publish-scheduled-updates` claims up to 50 due rows with `FOR UPDATE SKIP LOCKED`, checks the item is still active and the reply parent is owned, writes the update with the scheduled identity as its post identity, and records `published` in the same transaction. A removed item fails permanently with a retained reason; a transient database failure uses the reference's `1, 2, 4, 8` minute automatic retry up to five. The GraphQL `scheduleItemUpdate` mutation creates the intent; the read-side conversations screen is still its own area.

Two PostgreSQL checks cover due/future publication, replay without a duplicate update, and permanent failure for a removed item.

