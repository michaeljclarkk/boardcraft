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

## Explore the API

Use the same commands from a terminal or an agent with shell access. These examples
use PowerShell 7.3 or later for native JSON argument quoting. Put the executable on
PATH to use the short name.

```powershell
boardcraft schema
boardcraft schema Query
boardcraft schema Mutation
boardcraft query '{ navigation { boards { id name } } }' --json
boardcraft query 'query Inspect($t:String!){ __type(name:$t){ name kind } }' --variables '{"t":"Query"}'
boardcraft mutation 'mutation Probe { __typename }'
Get-Content -Raw .\operations.graphql | boardcraft query - --operation ReadBoards
```

`schema` lists root operations and types. Pass a type name for its fields, arguments,
input fields and enum values. The probe returns the mutation root name without
changing data. Both commands accept a document of up to 64 KiB, a JSON object
with `--variables`, and `--operation` to select a named operation. The server
checks the selected operation against the command before executing it. Responses
retain the GraphQL envelope. Check stderr for errors, including any partial data.
The desktop sends requests directly to the same GraphQL service used by MCP.

## Work with boards and items

Use `boards list` for board UUIDs. `boards get` includes group IDs and columns.
Copy group IDs exactly, including any prefix. These examples use PowerShell
variables for IDs returned by previous calls.

```powershell
boardcraft boards get $board
boardcraft users list
boardcraft users list "Alex"
boardcraft items list $board --offset 0
boardcraft items create $board --group $group --title "Replace router"
boardcraft items get $itemId --board $board
boardcraft items update $itemId --title "Replace office router"
boardcraft items update $itemId --column $notesColumn --value '{"kind":"text","value":"Rack 2"}'
boardcraft items move $itemId --group $destinationGroup
boardcraft updates list $itemId
boardcraft updates reply $itemId $postId "Confirmed"
boardcraft files upload $itemId .\receipt.pdf
boardcraft files list $itemId
boardcraft files download $itemId $fileId .\receipt-copy.pdf
boardcraft items archive $itemId
```

`items list` returns up to 100 rows. Follow `next_offset` until null. Updates and
files also accept `--offset N`. Append `--board $board` to scope any existing-item
command. A move changes groups on the same board. Edit one field per call and
match the cell kind to the column. The CLI reads current revisions for edits.
Use a nonempty regular file for uploads. Downloads require a new path and never
overwrite an existing file.

## Manage views

```powershell
boardcraft views list $board
$view = boardcraft views create $board --name "Planning" --kind kanban --json | ConvertFrom-Json
boardcraft views get $board $view.id
boardcraft views update $board $view.id --name "This week"
boardcraft views delete $board $view.id
```

Choose `table` (default), `kanban`, `calendar`, `timeline`, `gantt`, `map`, `charts`
or `form`. Creation uses the app’s defaults. Some views need further setup, such
as selecting a Location column for a map. To supply a full settings object on
create or update, pass `--settings` with JSON. Start from the `settings` returned
by `views get` and serialize with `ConvertTo-Json -Depth 100 -Compress`. Omitting
settings during a rename preserves them. The view kind is fixed at creation.
The main view cannot be deleted.

## Capture a board view

```powershell
boardcraft screenshot .\current.png --json
boardcraft screenshot .\planning.png --board $board --view $viewId --json
```

Keep one signed-in Windows window open. Without IDs the command captures the current
board. Supplying both IDs navigates that same window to the saved view and leaves it
there. Save to a new path. The result includes the board and view IDs, pixel dimensions
and PNG byte count. An agent can attach that file to its reply.

The image covers the visible board area, including its header, tabs and any overlays
in that area. Off-screen rows, the workspace sidebar and other apps are outside the
capture. Close sensitive panels before sharing the image.

## Run a column button

```powershell
$click = [guid]::NewGuid()
boardcraft buttons run $itemId --column $buttonColumn --click-id $click --board $board --json
boardcraft buttons run $subitemId --column $buttonColumn --board $board --json
```

Use a column with kind `button` from `boards get` and the exact parent or subitem
UUID. This runs the button’s configured Boardcraft automations under the current
account. Check `outcome` for `succeeded` or `condition_not_met`. Without `--click-id`
each invocation is a new click. For safe retries, generate a UUID before the first
request and reuse it only for that same account, item and button. No shell command
is accepted as a button action.

## Session access

The desktop listens on a local socket in `%LOCALAPPDATA%\Boardcraft\cli`.
Programs running as your Windows user can issue these commands with the mounted
session’s permissions. Keep the profile directory private. Close extra instances or
windows signed into different sessions before issuing commands. Sign out or exit to
stop access. The CLI accepts no credentials, API keys, server overrides or recovery
commands. MCP remains available separately with API keys. Administrative recovery
stays in the [server tools](deployment.md).
