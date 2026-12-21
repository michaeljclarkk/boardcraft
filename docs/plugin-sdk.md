# Write a private Rust plugin

A plugin is an ordinary Rust executable. Boardcraft registers its manifest at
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
