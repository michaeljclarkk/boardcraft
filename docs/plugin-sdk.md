# Write a private Rust plugin

For [native UI](#native-ui) and [automation choices](#automation-extensions),
install a [manifest and board grant](plugins.md#native-contributions-on-one-board).
The following setup applies to external title readers and watchers.

An external plugin is an ordinary Rust executable. Boardcraft registers its manifest at
startup. You start the executable separately, with the credentials of that
installation. Use a development board with non-sensitive titles.

## Create a project

Use the [tested Rust toolchain](dependencies.md#toolchain-policy) and a native
compiler. On Windows install the C++ build tools and CMake for TLS dependencies.
Allow Cargo to resolve dependencies on the first build. The copy gets its own
`Cargo.lock`. Copy the [starter](../crates/boardcraft-plugin/starter)
to a new directory outside this checkout. For example, from the Boardcraft root
in PowerShell, with a new sibling directory named `myplugin`:

```powershell
Copy-Item -Recurse crates/boardcraft-plugin/starter ../myplugin
Set-Location ../myplugin
```

In the copy's `Cargo.toml`, change the dependency to point at the SDK.
For a sibling checkout named `boardcraft`, use

```toml
boardcraft-plugin = { path = "../boardcraft/crates/boardcraft-plugin" }
```

Run `cargo build` and `cargo doc --open` from the copy. Open
`boardcraft_plugin` in the crate list for Rustdoc. The starter reads active
item and subitem titles, prints their count and exits. It needs only
`read_titles`. If you rename the installation, change the manifest ID and
installation directory to match.

## Install and run

1. Give the operator [boardcraft.toml](../crates/boardcraft-plugin/starter/boardcraft.toml)
   from your copy to install as `custom_plugins/myplugin/boardcraft.toml`.
   Follow [installation and grants](plugins.md) for startup, board selection and
   a unique token. Never put a token in the project or pass it as an argument.
2. Use a separate shell without the server's database credentials or keys.
   Supply `BOARDCRAFT_PLUGIN_TOKEN` privately to the plugin process. Use a
   trusted HTTPS server origin, or literal loopback HTTP for development.
   The SDK disables redirects and system proxies.
3. In the project directory, replace `BOARD_UUID` with the approved UUID and run

```sh
cargo run -- http://127.0.0.1:5086 BOARD_UUID
```

## Follow renames

Install the [job-summary manifest](../crates/boardcraft-plugin/examples/job-summary/boardcraft.toml)
as `custom_plugins/job-summary/boardcraft.toml` with its own credential and both
title permissions. From a [prepared Boardcraft checkout](development.md), with
the job-summary token in the environment, run

```sh
cargo run --locked -p boardcraft-plugin --example job-summary -- http://127.0.0.1:5086 BOARD_UUID
```

The [example](../crates/boardcraft-plugin/examples/job-summary/main.rs) treats
each active title as a job, prints the count and up to five titles, and refreshes
after a rename. Keep that output private. Subscribe before reading to avoid
missing a rename during startup. Only one live subscription per installation
is supported. A new one replaces the old one. Events contain a board UUID.
They have no replay, so restart with a fresh read after disconnection. Additions
and deletions alone don't trigger a rename hint.

Try a different board UUID with the starter to check denial. Revoke the
job-summary grant while watching, rename again and verify the stream ends
without another summary. Restart the example to confirm access stays blocked.
Stop the plugin with Ctrl+C and verify normal editing continues.

## Troubleshooting

| Failure | Check |
| --- | --- |
| `Unauthorized` | Registration, matching installation token and revocation. |
| `Forbidden` | Manifest permissions, board UUID, operator grants and current board access. |
| `Incompatible` | Server origin, extension API v1 support and manifest version. |
| `TooManyTitles` | Choose a board with at most 1,000 active titles including subitems. |
| `Connection` or `Http(503)` | Server availability, TLS trust and direct connectivity. |
| `Disconnected` | Check revocation, another instance, and proxy buffering or timeouts before restarting. |

## Native UI

Use [boardcraft_plugin::ui](../crates/api/src/plugins/ui.rs) to construct
`Manifest.ui` in Rust. You can also write the same declarations directly in
`boardcraft.toml`. Include `contribute_ui` in both the manifest and the
operator grant. Restart the server after changing the manifest.

```toml
[ui.workspace_sidebar]
label = "Job register"

[ui.item_panel]
title = "Job summary"
components = [
  { kind = "field", label = "Job", source = "item_title" },
  { kind = "field", label = "Stage", source = "group_name" },
  { kind = "text", text = "Confirm the stage before scheduling a visit." },
]
```

The equivalent Rust value uses the same validation as registration.

```rust
use boardcraft_plugin::ui::{Component, Contributions, Entry, Panel, Source};

let ui = Contributions {
    workspace_sidebar: Some(Entry { label: "Job register".into() }),
    item_panel: Some(Panel {
        title: "Job summary".into(),
        components: vec![
            Component::Field { label: "Job".into(), source: Source::ItemTitle },
            Component::Field { label: "Stage".into(), source: Source::GroupName },
            Component::Text { text: "Confirm the stage before scheduling a visit.".into() },
        ],
    }),
};
assert!(ui.is_valid());
```

Either point can be omitted. The workspace entry is a searchable shortcut
to the granted board, also available in the mobile workspace list. Open an
item and choose **Item Card** to see the panel. Fields resolve from the
current item snapshot on the device. The other supported source is
`board_name` (`Source::BoardName`). No item data goes to a plugin through
these controls. All members with board access can read the supplied text,
so keep credentials out of it.

Use 1–16 components per panel. Titles and labels allow 64 characters,
text allows 512. Empty, whitespace-only or control-containing values fail
validation. Components cannot embed scripts, links or markup.

## Automation extensions

To offer a custom choice in **Automations**, declare a named block in
`boardcraft.toml`. The server discovers it at startup. Grant
`contribute_automations` on the intended board in both files. No separate
process or access to item titles is needed. A complete example follows.

```toml
id = "review"
api_version = 1
permissions = ["contribute_automations"]

[[automations]]
name = "Submitted for review"
trigger = { kind = "column_changed", column_id = "Name", value = "Review" }

[[automations]]
name = "Has a title"
condition = { column_id = "Name", operator = "is_not_empty" }

[[automations]]
name = "Ask creator to review"
action = { kind = "notify", recipient = "creator", title = "Review requested", message = "Please review this item." }
```

Rust authors can populate `Manifest.automations` using
[boardcraft_plugin::automation](../crates/api/src/plugins/automation.rs).
Use at most 32 entries. Each needs a name of 1–80 characters without control
characters or surrounding whitespace, and exactly one of `trigger`,
`condition` or `action`. Use the [native fields and kinds](../crates/api/src/automation.rs)
in snake case. For board-specific columns, supply the column ID from the
board's automation catalog. Never put secrets in a block. Board readers
can see the definitions.

For programmatic discovery, read `automationCatalog(boardId: …)` using
the signed-in board client. Each `automations` entry identifies the
installation in `pluginId` and contains the populated block. Omit
`plugin_id` from manifests. Boardcraft supplies it after checking grants.

1. As a board owner, choose **Automate** on the board toolbar. On an empty
   board, **Available in the builder** lists each contributing installation.
   Choose **Create**. The editor shows per-plugin counts of triggers,
   conditions and actions. Search for the installation
   ID in the trigger picker, the column picker under **Add condition** and
   the action picker. Select the three entries above.
2. Check the expanded fields, edit as needed and save. Rename an item to
   `Review` and inspect automation history for one successful run. A rename
   to a different title should not match.
3. To withdraw the choices, revoke the grant and reload the board. Drafts
   and saved rules contain copies. Disable or archive saved rules separately
   to stop their effects.

Under **Manage**, search by rule name or recipe text. **Filter** shows
enabled rules only. Use the compact view button for shorter rows. Click
a recipe to edit it, use its switch to enable or disable it, or open the
three-dot control for details, duplication, archiving and **View runs**.
**Run history** shows execution results. **Archived** lets an owner
restore a rule.

Blocks compose Boardcraft operations. The server validates the complete
rule and executes it with the same permissions as a manually authored rule.
It never calls plugin code during a board write. Each rule is evaluated at
most once per accepted change, including effects that would trigger it
again. The database records a unique key per item, event source (or item
revision) and rule before applying effects. A duplicate key skips the
effects. Separate saved rules have separate keys.
