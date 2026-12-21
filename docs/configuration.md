# Configuration

## Server

[Server startup](../crates/boardcraft-server/src/main.rs) reads process variables before
the ignored `.env` in the working directory. The [example](../.env.example) contains
no credentials and leaves the database unset. For direct startup, copy it to `.env`
and configure your own database. The Windows helper needs no file.

Start the server in a trusted, persistent directory. The default web path is
`crates/web/dist` under that directory. Account uploads and retained ZIPs use
`.local/account-inbox` and `.local/account-archives` there. Starting at the checkout
root preserves existing paths. If relocating, preserve both folders with the database
and pass `--web` if the bundle lives elsewhere. Keep private files outside the web root.

For [private Rust plugins](plugins.md), keep `custom_plugins/` and `plugin_grants/`
in that trusted working directory. Restart to discover manifests. Grant changes
take effect without restarting the server.

| Setting | Effect |
|---|---|
| `--database` | Overrides `BOARDCRAFT_DATABASE_URL`. One of these is required. `BOARDCRAFT_TEST_DATABASE_URL` is reserved for tests. |
| `--bind` | Numeric IPv4 and port. Defaults to `127.0.0.1:5085`. |
| `--web` | Directory containing the built browser app. Pass `crates/web/dist` from the root. |
| `--credentials-file` | New private file for [first installation](deployment.md). |
| `BOARDCRAFT_API_KEY_PROTECTION` | Protection material for stored API keys. Preserve it separately across restores. |

## Local PostgreSQL

The Windows helper uses native PostgreSQL on loopback port 55437. If its binaries
aren’t on PATH, set `postgresBin` in the optional `.private/dev.json` to the absolute
path of your PostgreSQL `bin` directory. Use forward slashes in JSON paths.

The default cluster and user-protected credentials live under
`%LOCALAPPDATA%\Boardcraft\postgres-dev`. An absolute `postgresRoot` selects a different
directory. Changing it doesn’t migrate data. `toolHome` optionally relocates Cargo,
rustup and the default target for helper-launched processes.

`postgres exec` sets **both** database variables for its child to the local
`boardcraft_test` database. Running the server directly may select a different database.
Before starting the server, compare the chosen host, port and database name without printing passwords.

## Clients

- **Windows** remembers the server in `%LOCALAPPDATA%\Boardcraft\server-url.txt`
  and keeps drafts per origin. Use `boardcraft.exe connect 127.0.0.1:5085 <board-uuid>`
  to open a board. A bare UUID uses `BOARDCRAFT_SERVER` or `http://127.0.0.1:5085`.
- **Browser** uses the origin that served the app. Keep the same host and port.
- **Android** stores the chosen URL, session and drafts in app-private no-backup storage.
  `BOARDCRAFT_ANDROID_SERVER` sets a build-time default. See [Android setup](../android/README.md)
  for device selection and signing.

## Desktop CLI

See the [Desktop CLI guide](cli.md) for PowerShell examples, JSON output and session access.
