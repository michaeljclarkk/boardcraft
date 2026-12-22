# Private plugins

## Native contributions on one board

Install [review-tools](../crates/boardcraft-plugin/examples/review-tools/boardcraft.toml)
to try both native UI and automation. This example needs no token, executable
or title access. It supplies a workspace shortcut, an Item Card panel and
three choices in the native automation builder.

1. Copy the example to `custom_plugins/review-tools/boardcraft.toml` under
   the server working directory. Restart the application server and look
   for `Registered required plugin review-tools`.
2. Use the [board and account queries](#grant-access) below. Create
   `plugin_grants/review-tools.toml` with these values.

```toml
workspace_id = "WORKSPACE_UUID"
board_id = "BOARD_UUID"
account_id = "ACCOUNT_UUID"
permissions = ["contribute_ui", "contribute_automations"]
```

3. Reload the workspace. Look for **Review board** in its sidebar and
   **Review details** on an item's **Item Card**. As an owner, open
   **Automations** and start a rule. Check for one plugin trigger, one
   condition and one action. Search for `review-tools` in the respective
   pickers. Another board should offer none of these choices.

### How Boardcraft discovers automation capabilities

Boardcraft scans manifests at startup. Each `[[automations]]` entry declares
one trigger, condition or action. The board's automation catalog lists
the approved entries automatically. There is no separate registration
command. A signed-in board reader can inspect the same catalog with GraphQL.

```graphql
query PluginChoices($board: UUID!) {
  automationCatalog(boardId: $board) {
    automations {
      pluginId
      name
      trigger { kind }
      condition { operator }
      action { kind }
    }
  }
}
```

Group entries by `pluginId` and check which fields are populated. An
empty list means no automation blocks are available on this board.
Check the server's startup messages, the two permission lists, the
workspace and board IDs and the grant account's current read access.
The server checks grants again on each catalog request. After a grant
change, reopen the builder. After a manifest change, restart the server
first. UI contributions refresh with navigation and item reads.

Selecting a block copies it into an editable draft. Only an owner can
save a rule. **Revoking the grant removes future choices.** To stop a
saved rule, disable or archive it in Automations. See the
[Rust components](plugin-sdk.md#native-ui) and
[automation example](plugin-sdk.md#automation-extensions) for authoring,
duplicate handling and loop prevention.

## For workspace members

Your operator can require a private app for a board. Ask them which apps are
installed and where they send data. A title reader can see all active item
and subitem titles on its approved board, including edits you make. A watcher
can also learn when someone renames an item. The app cannot edit the board.
It runs independently of your sign-in. Closing Boardcraft or signing out
does not disable it. Contact the operator to revoke access. You can keep
working if the app stops.

## Register a required installation

Use the [application server](deployment.md). Paths below are relative to its
trusted working directory, normally the checkout root for development or
`%ProgramData%\Boardcraft` for the Windows service. Protect both directories
so only operators can write and the service can read. Keep them outside the
web root. Never give a plugin access to the server account, private files,
database, or user sessions. Run trusted code locally for development. Use
a separate host or restricted account for other deployments.

Copy the [example manifest](../crates/boardcraft-plugin/examples/job-summary/boardcraft.toml)
to `custom_plugins/job-summary/boardcraft.toml` and restart the server.
Each immediate folder must have its own matching ID using lowercase ASCII
letters, digits or hyphens. For a one-shot reader omit `watch_titles`.

```toml
id = "job-summary"
api_version = 1
permissions = ["read_titles", "watch_titles"]
```

Check standard error on direct startup for each registration or skipped
folder. Unknown fields, unsupported versions and invalid permissions fail
individually. Boardcraft reads the manifests only. Registration grants no
access and starts no process.

## Grant access

Choose one board, its workspace and an active account with the minimum
necessary read access. The account limits the app's access even when signed
out. For an operator with database access, these read-only queries identify
the UUIDs. Check names carefully before granting.

```sql
SELECT w.name, w.id AS workspace_id, b.name, b.board_id
FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id
WHERE b.active AND w.active;
SELECT username, id AS account_id FROM accounts WHERE active;
```

For an external title reader or watcher, generate a fresh token for each
installation. This PowerShell 7.4+ example
sets the token in a private shell and prints only its digest. Supply the token
only to the trusted plugin process, via a secret store or its environment.
Keep it out of command arguments, manifests, logs and source control.

```powershell
$id = "job-summary"
$secret = [Security.Cryptography.RandomNumberGenerator]::GetBytes(32)
$env:BOARDCRAFT_PLUGIN_TOKEN = "$id." + [Convert]::ToHexString($secret).ToLowerInvariant()
$bytes = [Text.Encoding]::UTF8.GetBytes($env:BOARDCRAFT_PLUGIN_TOKEN)
[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
```

Create `plugin_grants/job-summary.toml` separately. Replace all four example
values. Each grant applies to that installation only.

```toml
token_sha256 = "LOWERCASE_HEX_DIGEST"
workspace_id = "WORKSPACE_UUID"
board_id = "BOARD_UUID"
account_id = "ACCOUNT_UUID"
permissions = ["read_titles", "watch_titles"]
```

Run the [SDK example](plugin-sdk.md#follow-renames) with the approved board
UUID. Both manifest and grant must allow each operation. A watcher also needs
`read_titles`. Review any expansion before updating either file. Use loopback
HTTP for local development or a trusted HTTPS endpoint that forwards the
correct Host and streams responses without buffering.

## Revoke, update or remove

Delete the grant to block new reads and event delivery without a restart.
Streams recheck access before sending hints and at ten-second heartbeats.
Previously delivered data cannot be recalled. For rotation, replace the
grant with a fresh digest and restart the plugin using its new token.
Replace the manifest folder and restart Boardcraft to update registration.
To uninstall, revoke first, stop the independent process, move its folder
outside `custom_plugins` and restart Boardcraft.

## HTTP v1

Send exactly one `Authorization: Bearer <id>.<64 lowercase hex digits>`
header. The grant digest covers the entire token including the ID and dot.
Use a non-browser client without cookies or Origin. The [Rust contracts](../crates/api/src/plugins.rs)
define paths and payloads.

| GET path | Result |
| --- | --- |
| `/extensions/v1/boards/{uuid}/titles` | JSON `{"board_id":"…","titles":["Job A"]}` for up to 1,000 active items including subitems. |
| `/extensions/v1/boards/{uuid}/events` | Server-sent events with `data: {"board_id":"…"}` on committed item renames. Ignore comment lines. |

Subscribe before reading. Hints can coalesce. A new subscription replaces
the previous one for that installation. There is no replay. Read again on
reconnect. A changed grant ends the stream. Check the grant before retrying.
Only renames trigger hints. Other changes require a fresh read.

Expect 400 for duplicate credentials, 401 for an unknown installation,
missing or invalid credential or missing grant, 403 for denied scope,
board or account access, 404 for an unsupported path or version, 413 for
too many titles and 503 for database unavailability.
