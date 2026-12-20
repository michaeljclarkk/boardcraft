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

Keep one Windows desktop instance running and signed in. In PowerShell, run the same
executable from its folder or put that folder on PATH. Running it without arguments
opens the app. Double-clicking it can briefly show a console while the app starts.
Commands connect to the running desktop without opening a window. The profile menu
under **Desktop CLI** shows examples on all clients.

```powershell
.\boardcraft.exe --help
.\boardcraft.exe boards list
.\boardcraft.exe items search "Replace router"
.\boardcraft.exe notifications list --unread --json
```

Use the UUIDs returned by search. Check the board and item before writing.
This example stops unless exactly one item has that title on the specified board.

```powershell
$page = .\boardcraft.exe items search "Replace router" --json | ConvertFrom-Json
$items = @($page.results | Where-Object {
    $_.title -eq "Replace router" -and $_.board_name -eq "Network maintenance"
})
if ($LASTEXITCODE -ne 0 -or $page.has_more -or $items.Count -ne 1) { throw "Check search results" }
$item = $items[0]
.\boardcraft.exe items update $item.item_id --status "Done" --board $item.board_id
if ($LASTEXITCODE -ne 0) { throw "Check the status before continuing" }
.\boardcraft.exe updates add $item.item_id "Router replaced successfully" --board $item.board_id
```

Omitting `--board` looks for the item across visible boards. Status uses the board’s
main Status column and requires one active matching label. Updates accept Markdown.
Search accepts `--offset N` for subsequent pages. Add `--json` for one JSON object on
stdout or a JSON error on stderr. Exit codes are 0 for success, 1 for a failed request
and 2 for invalid arguments. When a write is interrupted, check the item before retrying.

The desktop listens on a local socket in `%LOCALAPPDATA%\Boardcraft\cli`.
Programs running as your Windows user can issue these commands with the mounted
session’s permissions. Keep the profile directory private. Close extra instances or
windows signed into different sessions before issuing commands. Sign out or exit to
stop access. The CLI accepts no credentials, API keys, server overrides or recovery
commands. MCP remains available separately with API keys. Administrative recovery
stays in the [server tools](deployment.md).
