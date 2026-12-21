# Run a Boardcraft server

## Windows installer

Run the x64 MSI and approve the Windows administrator prompt. Choose **Complete**
for a personal workspace. **Client only** installs the desktop app and Start menu
shortcut for an existing server. **Server only** installs the Windows service,
browser app and PostgreSQL without the desktop app. Complete installs both features.

1. Leave **Open Boardcraft and finish setup** checked and click **Finish**.
   Approve the administrator prompt to authorise setup on this PC.
2. In the browser enter your name, email, password and workspace name.
   **Create workspace** signs you in and opens the Welcome board.
3. For another link, choose **Boardcraft - Finish setup** from Start. Each link
   expires after 15 minutes. Only the newest works. Once setup is complete the
   shortcut opens [Boardcraft](http://127.0.0.1:5085/) without creating another owner.
   Reinstalling preserves accounts. Sign in to the desktop app separately using
   your email and password at `127.0.0.1:5085`. Development uses port 5086.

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

On first start open the single-use link printed in the private server terminal.
Enter your owner details and workspace name. The link expires after 15 minutes.
Anyone with the link and access to the listener can claim the workspace.

On Linux or in a container, run `boardcraft-server setup-link` in a private
interactive terminal with the same database configuration to issue a new link.
Pass the same `--bind` for a non-default listener. You can also use a private
SSH tunnel to reach the loopback port. For a container, map the application port
to host loopback on the same port. The wildcard bind address produces a loopback link.

Redirected output omits setup links. For unattended startup or link renewal add
`--credentials-file PATH` with a new file in a private directory outside the web
bundle. Windows inherits directory permissions. Unix creates the file with mode
0600. Delete it after use. Restarting a pending server or issuing a new link
invalidates the previous one. Completed installations reject link issuance.

Clients connect to the application listener. Keep PostgreSQL private.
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
.\target\debug\boardcraft-server.exe reset-password "Alex Lee"
```

The reset revokes that owner’s existing sessions. Deliver the temporary password
privately to the verified owner. They must replace it at sign-in. Recovery cannot
create an account or reactivate a disabled one.

## Upgrade

[Back up and test recovery](database.md) first. Stop the old server, replace the
binary and web bundle together, then start against the same database. The server
loads browser assets at startup. Reload the page, sign in again and check an existing
board and attachment. For rollback use the matching pre-upgrade database and binary.
