# Troubleshooting

## Lost owner password

Confirm the [database selection](configuration.md#server) first. For the Windows
development helper, run this from the checkout root with the active owner’s username.

```powershell
cargo run --locked --manifest-path tools/Cargo.toml -- postgres exec -- cargo run --locked -p boardcraft-server -- reset-password admin
```

For a direct installation, use `.\target\debug\boardcraft-server.exe reset-password admin`
with the server’s database environment. This replaces the owner’s password and revokes
their existing sessions. Sign in with the new temporary password and change it.

## No first-run password

Use an interactive terminal or a [new credentials file](deployment.md).
After interrupted delivery, retry with a fresh path. Existing installations never
recreate deleted users or boards on restart, even if the schema is empty.

## Missing sources or wrong compiler

Run [prepare-web](development.md#build-the-clients-and-server) before root Cargo commands
and `prepare-mobile` for Android. Check `rustup show active-toolchain` at the root and
in `crates/web`. Only the latter should select nightly. Avoid editing generated `.deps` trees.

## Old UI or rejected browser session

Check which process owns port 5085. Rebuild the bundle, restart the matching Boardcraft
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
