# Desktop CLI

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

## Update an item and post an update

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

## Session access

The desktop listens on a local socket in `%LOCALAPPDATA%\Boardcraft\cli`.
Programs running as your Windows user can issue these commands with the mounted
session’s permissions. Keep the profile directory private. Close extra instances or
windows signed into different sessions before issuing commands. Sign out or exit to
stop access. The CLI accepts no credentials, API keys, server overrides or recovery
commands. MCP remains available separately with API keys. Administrative recovery
stays in the [server tools](deployment.md).
