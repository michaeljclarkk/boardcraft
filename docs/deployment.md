# Run a Boardcraft server

## Windows installer

Run the x64 MSI and approve the Windows administrator prompt. Choose **Complete**
for a personal workspace. **Client only** installs the desktop app and Start menu
shortcut for an existing server. **Server only** installs the Windows service,
browser app and PostgreSQL without the desktop app. Complete installs both features.

1. On the server PC open PowerShell **as Administrator**. In private, run
   `Get-Content "$env:ProgramData\Boardcraft\first-login.txt"`.
2. Open [Boardcraft](http://127.0.0.1:5085/) or choose `127.0.0.1:5085` in the
   desktop app. Sign in as `admin` with that password and replace it.
3. Delete `first-login.txt` after signing in. Reinstalling keeps existing accounts.
   Development uses a separate database and `cargo bc-start` listens on 5086.

The automatic **Boardcraft** service runs as `NT SERVICE\Boardcraft`. It reads
the restricted `%ProgramData%\Boardcraft` directory. Check `startup-error.txt`
and `postgres.log` there if startup fails. PostgreSQL 17 listens on loopback
port 55439. The application connects as the non-superuser `boardcraft`.

To use an existing database, stop the service, set `BOARDCRAFT_DATABASE_URL` in
that directory's `.env` and restart the service. This switches databases without
copying data. Supply the original `BOARDCRAFT_API_KEY_PROTECTION` when restoring.
The service reads these settings from the file only. Keep the default loopback
listener unless you have secured the network. Use `BOARDCRAFT_BIND` to override
the application listener. The installer opens no firewall ports.

Back up before upgrading. For a cold backup of the bundled workspace, stop
**Boardcraft**, check that PostgreSQL has stopped, and copy the entire private
directory to secure storage. Restart the service afterwards. For migration to
another platform use a [logical dump](database.md#backup-and-restore) with host
`127.0.0.1`, port `55439`, user and database `boardcraft` and the password in
`boardcraft.key`. Preserve `protection.key` and `.local` separately.
Uninstall via Windows Settings. Workspace files stay on disk.

## Direct startup

Use a source-built server, its matching WebAssembly bundle and native PostgreSQL.
The following setup listens on the local machine.

1. [Build the release artifacts](development.md#release-builds).
2. Provision a dedicated PostgreSQL database with schema creation privileges.
   Set `BOARDCRAFT_DATABASE_URL` in the server process environment. Check the
   [configuration precedence](configuration.md#server) before starting.
3. From the checkout root, run the executable in an interactive terminal.

```powershell
.\target\release\boardcraft-server.exe serve --bind 127.0.0.1:5085 --web crates/web/dist
```

On a fresh database the server applies migrations and issues a temporary password for
`admin`. For unattended startup add `--credentials-file PATH` with a new file in a
private directory outside the web bundle. Windows inherits directory permissions.
Unix creates the file with mode 0600. Redirected stdout cannot receive credentials.
Remove the file after changing the password.

Open [the server root](http://127.0.0.1:5085/), sign in and confirm the Welcome board
opens. Clients connect to the application listener. Keep PostgreSQL private.
The server uses HTTP and connects to PostgreSQL without TLS. Keep this setup isolated.

## Recover an active owner account

Only an authorised server operator should perform recovery. The command relies on
PostgreSQL permissions to change the owner’s credentials and revoke sessions.
It checks neither OS elevation nor the current Boardcraft password. Restrict access
to the server environment and any `.env` file containing database credentials.

Confirm the [target database](configuration.md#server) and active owner’s username.
From the checkout root, use the server’s database configuration in a private
interactive terminal. Replace `admin` if the owner has a different username.

```powershell
.\target\debug\boardcraft-server.exe reset-password admin
```

The reset revokes that owner’s existing sessions. Deliver the temporary password
privately to the verified owner. They must replace it at sign-in. Recovery cannot
create an account or reactivate a disabled one.

## Upgrade

[Back up and test recovery](database.md) first. Stop the old server, replace the
binary and web bundle together, then start against the same database. The server
loads browser assets at startup. Reload the page, sign in again and check an existing
board and attachment. For rollback use the matching pre-upgrade database and binary.
