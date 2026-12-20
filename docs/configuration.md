# Configuration

## Server

[Server startup](../crates/boardcraft-server/src/main.rs) reads process variables before
the ignored `.env` file. Keep secrets out of the checkout’s tracked files.

| Setting | Effect |
|---|---|
| `--database` | Overrides `BOARDCRAFT_DATABASE_URL`. If neither is set, the server tries `BOARDCRAFT_TEST_DATABASE_URL`. |
| `--bind` | Numeric IPv4 and port. Defaults to `127.0.0.1:5085`. |
| `--web` | Directory containing the built browser app. Pass `crates/web/dist` from the root. |
| `--credentials-file` | New private file for [first installation](deployment.md) or owner recovery. |
| `BOARDCRAFT_API_KEY_PROTECTION` | Protection material for stored API keys. Preserve it separately across restores. |

## Local PostgreSQL

The Windows helper uses native PostgreSQL on loopback port 55437. If its binaries
aren’t on PATH, create `.private/dev.json` with your actual installation directory.

```json
{
  "postgresBin": "C:/Program Files/PostgreSQL/17/bin"
}
```

The default cluster and user-protected credentials live under
`%LOCALAPPDATA%\Boardcraft\postgres-dev`. An absolute `postgresRoot` selects a different
directory. Changing it doesn’t migrate data. `toolHome` optionally relocates Cargo,
rustup and the default target for helper-launched processes.

`postgres exec` sets **both** database variables for its child to the local
`boardcraft_test` database. Running the server directly may select a different database.
Before recovery, compare the chosen host, port and database name without printing passwords.

## Clients

- **Windows** remembers the server in `%LOCALAPPDATA%\Boardcraft\server-url.txt`
  and keeps drafts per origin. Use `boardcraft.exe connect 127.0.0.1:5085 <board-uuid>`
  to open a board. A bare UUID uses `BOARDCRAFT_SERVER` or `http://127.0.0.1:5085`.
- **Browser** uses the origin that served the app. Keep the same host and port.
- **Android** stores the chosen URL, session and drafts in app-private no-backup storage.
  `BOARDCRAFT_ANDROID_SERVER` sets a build-time default. See [Android setup](../android/README.md)
  for device selection and signing.
