# Troubleshooting

## Known issues

- **Checkbox items** — Checkbox item support is incomplete. Verify the result of
  a checkbox edit after reopening the item before relying on it to track completion.
- **Selected item controls** — Selecting a subitem does not offer a way to
  convert it back into a top-level item. Check the intended hierarchy before
  converting a parent item into a subitem.

See [open checks](testing.md#open-checks) for reports that still need reproduction.

## Locked out of an existing workspace

Contact the person who operates your Boardcraft server privately. Keep passwords and
database connection details out of support requests.

## No first-run password

Use an interactive terminal or a [new credentials file](deployment.md).
After interrupted delivery, retry with a fresh path. Existing installations never
recreate deleted users or boards on restart, even if the schema is empty.

## Missing sources or wrong compiler

Run [prepare-web](development.md#build-the-clients-and-server) before root Cargo commands
and `prepare-mobile` for Android. Check `rustup show active-toolchain` at the root and
in `crates/web`. Only the latter should select nightly. Avoid editing generated `.deps` trees.

## Old UI or rejected browser session

Check which process owns port 5085 (5086 for `cargo bc-start`). Rebuild the bundle, restart the matching Boardcraft
server with the correct `--web` directory and reload the same origin. Restart clears
browser session bindings. Sign in again.

## Missing boards or cluster login failure

Compare the helper’s `postgresRoot` and database with any direct `.env` configuration.
Keep the original Windows user and protected role files. For an older cluster with
different role names, [dump and restore](database.md#backup-and-restore) or upgrade
explicitly. Never reinitialise the cluster in place.

## Android can’t connect

Confirm the dedicated serial, repeat [ADB reverse](development.md#android) and check
the remembered URL. A physical device without forwarding needs a reachable server
address. A loopback listener accepts only local connections.
