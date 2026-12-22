---
name: plugin-skill
description: Build and verify private Boardcraft UI, automation and title-reader plugins through the public SDK.
---

# Build a Boardcraft plugin

For native extensions, start with [review-tools](../crates/boardcraft-plugin/examples/review-tools/boardcraft.toml).
Choose the approved board and the minimum scopes from
[installation and discovery](../docs/plugins.md#native-contributions-on-one-board).
Declare [UI components](../docs/plugin-sdk.md#native-ui) or
[automation blocks](../docs/plugin-sdk.md#automation-extensions) in the manifest.
Coordinate the grant and restart with the operator. Check the intended
board and a second board. In the builder verify each block by installation
ID, inspect the expanded draft and discard it unless saving is approved.
Manifest-only extensions need no executable, title access or token.

## External title readers

1. Identify the approved board, required output and who can see it. Use the
   [SDK guide](../docs/plugin-sdk.md) for exact build and run commands.
   Version 1 exposes active titles and rename hints. If the task requires
   other data or writes, explain that limit and stop before expanding access.
2. Copy the [starter](../crates/boardcraft-plugin/starter) outside the repository.
   Point the Cargo dependency to the local SDK. Pick a unique installation ID.
   Use `read_titles` alone unless live refresh is needed. For refresh add
   `watch_titles` and follow [job-summary](../crates/boardcraft-plugin/examples/job-summary/main.rs).
3. Run `cargo doc --open` in the copy and consult `boardcraft_plugin`.
   Use only its public types and methods. Keep credentials out of code,
   manifests, logs and chat. Minimise any output containing board data.
4. Run `cargo fmt --check` and `cargo build`. Coordinate [installation](../docs/plugins.md)
   and grants with the operator. The operator installs the manifest under
   `custom_plugins/<id>/` and restarts Boardcraft. Run the plugin separately
   with its own token. Never substitute a user session or database connection.
5. Verify the expected result on a development board and denial on a second
   board. For subscriptions, rename an item and verify one refresh. Have
   the operator revoke the grant, confirm reads and further delivery stop,
   then verify editing still works with the plugin stopped. Report what was
   tested and any unavailable checks without disclosing data.
