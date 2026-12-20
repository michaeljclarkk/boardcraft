# Deployment shape

This proposal describes a shared deployment. The repository does not yet include container images, a Compose file or automated packaging.

## Two containers

| Service | Role | Port |
|---|---|---|
| `boardcraft` | The server, API and Rust/WASM assets | **5078**, published |
| `db` | PostgreSQL | 5432, internal only |

Clients — desktop, browser and Android — connect to `http://<host>:5078`. They never connect to the database directly.

## Compose contract

- One `compose.yaml` at the repository root, two services, named volumes.
- `boardcraft-data` for application data; `db-data` for the database.
- The database publishes no host port. Inspect it with `docker compose exec db psql`.
- The app waits for a database healthcheck, then applies migrations once and fails fast on error.
- Values come from the environment or `.env`; no credentials or private paths in images or layers.
- Restart policy `unless-stopped`; stop grace period long enough to finish a commit.

## Network and access

- Development stays source-based and loopback-only.
- Shared use runs the app on `5078`, reachable on the private interface or tailnet; TLS terminates at the existing reverse proxy.
- No public ingress before authentication, session handling and access rules are in place.
- Keep the database private. Only the app container joins its network.

## Current status

Development uses native PostgreSQL. The [pgrust experiment](deferred.md) is deferred. Windows server packaging and the proposed container deployment remain separate release work.
