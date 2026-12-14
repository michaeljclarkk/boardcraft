# Deferred work

Owner decisions parked until an entry condition is met. These are **not** part of the port and must not be started without the owner.

## Move the database to pgrust

**Status:** local migration activated by the owner on 2026-12-14; shared deployment remains deferred. The local default is pgrust 0.3 after v0.4-beta rejected the existing board permission query. See the [runtime and migration details](development.md#local-pgrust-database) and [verification limits](workflows.md#2026-12-14--owner-directed-local-pgrust-migration). The criteria below concern shared deployment, not authorization for the owner's local experiment.

**What:** run boardcraft against [pgrust](https://github.com/malisper/pgrust) instead of PostgreSQL, using the same SQL and wire protocol. Ideally no application code changes.

**Why:** a Rust database with a faster analytical engine, without a second system.

**Why shared deployment remains deferred:**

- pgrust is v0.4-beta; the project targets production readiness in Q1 2027.
- Licence is AGPL-3.0. Confirm the network-use and distribution obligations before shipping it with boardcraft.
- It targets PostgreSQL 18.x. Our local cluster is 17, so the move needs a dump/restore or an upgrade first.
- Validate migrations, extensions, backup/restore and failure behaviour before trusting it with boards.

**Entry criteria:** pgrust is production-ready, the licence is cleared, and a disposable copy of the boardcraft database passes the full workspace suite, migrations, reconnect, rollback and backup/restore.

**Work when triggered:**

1. Pin the pgrust version or image and record it.
2. Dump the existing database and restore it into pgrust.
3. Run `cargo test --locked --workspace`, the PostgreSQL store tests, the loopback access tests and the desktop reconnect journey.
4. Verify backup/restore and a failed-save recovery on the new engine.
5. Keep PostgreSQL as the rollback target until the engine has run clean for an agreed period.

The local experiment adds no pgrust Cargo dependency or application packaging pipeline. Do not start shared deployment without owner direction.
