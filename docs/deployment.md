# Run a Boardcraft server

The supported setup is a source-built server, its matching WebAssembly bundle and native
PostgreSQL. The repository provides no production image, Compose stack or packaged service.
The following setup listens on the local machine.

1. [Build the server and browser bundle](development.md#build-the-clients-and-server).
2. Provision a dedicated PostgreSQL database with schema creation privileges.
   Set `BOARDCRAFT_DATABASE_URL` in the server process environment. Check the
   [configuration precedence](configuration.md#server) before starting.
3. From the checkout root, run the executable in an interactive terminal.

```powershell
.\target\debug\boardcraft-server.exe serve --bind 127.0.0.1:5085 --web crates/web/dist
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
