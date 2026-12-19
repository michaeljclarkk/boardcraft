# Deferred work

Owner decisions parked until an entry condition is met. These are not scheduled and must not be started without the Owner.

## Move shared deployment to pgrust

**Status:** local pgrust development is active; shared deployment remains deferred. The local default is pgrust 0.3 after v0.4-beta rejected the existing board permission query.

**What:** run Boardcraft against [pgrust](https://github.com/malisper/pgrust) instead of PostgreSQL, using the same SQL and wire protocol.

**Why:** a Rust database with a faster analytical engine, without a second system.

**Why shared deployment remains deferred:**

- pgrust v0.4 is still beta; Boardcraft targets production readiness in Q1 2027.
- Its AGPL-3.0 licence requires confirming network-use and distribution obligations before shipping it with Boardcraft.
- It targets PostgreSQL 18.x, while the original local cluster is 17 and needs a dump/restore or upgrade first.
- Migrations, extensions, backup/restore and failure behaviour need validation before it holds real boards.

**Entry criteria:** pgrust is production-ready, the licence has been cleared, and a disposable copy of the Boardcraft database passes the full workspace suite, migrations, reconnect, rollback and backup/restore.

**Work when triggered:**

1. Pin the pgrust version or image and record it.
2. Dump the existing database and restore it into pgrust.
3. Run `cargo test --locked --workspace`, the PostgreSQL store tests, the loopback access tests and the desktop reconnect journey.
4. Verify backup/restore and a failed-save recovery on the new engine.
5. Keep PostgreSQL as the rollback target until the engine has run clean for an agreed period.

The local setup adds no pgrust Cargo dependency or application packaging pipeline. Do not start shared deployment without Owner direction.
