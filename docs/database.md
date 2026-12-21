# PostgreSQL

## First installation

Server migration 0030 records installation state **before** schema creation. An existing
schema counts as provisioned even if empty. A fresh install stays pending through
migrations. Migration 0031 stores the latest link digest and expiration. Redemption
commits the owner, session, workspace, Welcome board and completion flag together.
Retry interrupted setup with a fresh link. Missing users
or boards never trigger a new installation.

## Migrations

Add numbered SQL to the owning crate. Never edit applied SQL or reuse numbers.
Hold the component advisory lock and commit the ledger record with the SQL.

| Owner | Ledger | Compatibility |
|---|---|---|
| Board | `boardcraft_migrations` | Preserve in-place legacy conversion. Version 53 is reserved for earlier account settings. |
| Jobs | `boardcraft_jobs_migrations` | Preserve existing job state. |
| Account | `boardcraft_account_migrations` | Baseline through 5. |
| Server | `boardcraft_server_migrations` | Baseline through 29. |

Use lower snake case, plural collections, `id`, `<entity>_id` and `<table>_<purpose>`
for indexes. Prefer additive changes. Check readers, writers, triggers, constraints and
data before retirement. Preserve divergent historical timestamps. Test fresh creation,
populated upgrades, repeat startup and rollback on failure.

## Backup and restore

Stop writers. Configure PostgreSQL client settings and substitute the actual database
names below. Restore into an empty, separately owned database. Keep the original intact.

```powershell
pg_dump -Fc -f boardcraft.dump boardcraft
pg_restore --exit-on-error --single-transaction --no-owner -d boardcraft_restore boardcraft.dump
```

Protect dumps like live data. Database attachments travel with the dump. Back up
configuration, API key protection material and external storage separately.

Start the matching server against the isolated restore with outbound integrations
disabled or isolated. Compare accounts, boards, attachments, saved views and migration
records. Verify sign-in and a second restart before switching databases. For rollback
use the matching binary and pre-upgrade backup. Never run older code on a newer schema.

## Alternative engines

Native PostgreSQL is the baseline. The opt-in WSL pgrust experiment requires the existing
container and credentials, `databaseEngine` set to `pgrust` and `pgrustDistro`.
Version 0.4-beta rejected a board permission query. Before reconsidering it, review
AGPL obligations and PostgreSQL 17 to 18 compatibility. Verify migrations, extensions,
access, reconnect, failed saves and restore on a disposable copy. Keep native PostgreSQL
available for rollback.
