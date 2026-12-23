# Rewrite the backend in Rust

## Why

Mnemosyne uses 1.9 GiB on the Coolify server, and its three Python processes hold about 1.25 GiB of it (worker 669 MiB, API 376 MiB, MCP 202 MiB, as reported by the Pyloros team from `docker stats` on 2026-12-23). CyberdyneAuth's Rust successor, Pyloros, runs its server in 15 MiB idle on the same machine.

## What Changes

- Replace the Python API, MCP server and worker with one Rust server process.
- Serve the web app's static build from that process and remove the Node container. The Svelte source stays: it runs in the browser, so porting it would save no server memory.
- Move the job queue and the per-repository lock from Redis to PostgreSQL and remove the Redis container. The Python queue stores pickled jobs, so a Rust worker could not share it in any case.
- Replace MinIO with RustFS behind the same S3 interface and settings.
- Take over the existing PostgreSQL schema in place. No dump, no re-index, no re-embedding.
- Fix installation on an empty database, which fails today: revision 0001 creates the current models, then 0002 adds columns that already exist.
- Keep unchanged: REST paths, bodies and status codes; MCP tool names, inputs and results; API keys; encrypted GitHub credentials; environment variable names; public domains.
- **BREAKING** (operators): Coolify's three domains must be mapped to one service, and `REDIS_URL` is ignored.
- **BREAKING** (admins): `GET /api/v1/admin/health` reports `queue` instead of `redis`.
- **BREAKING** (MCP connectors): clients that signed in through OAuth, such as claude.ai, must connect again once. API keys and direct bearer tokens keep working.

Expected result: 7 containers become 3 (server, PostgreSQL, RustFS), and the 1.25 GiB held by Python becomes under 100 MiB idle. RustFS uses about 30 MiB in rustdrive. PostgreSQL keeps the memory it uses today.

## Capabilities

### New Capabilities
- `server-runtime`: the single server process, its memory limits, adoption of an existing database, and the continuity of stored data and credentials across the upgrade.

### Modified Capabilities
- `mcp-interface`: the MCP server no longer has to be a separate service.
- `repository-sync`: the job queue no longer has to be Redis, and snapshots are keyed by repository in any S3-compatible store, which is what the code does today.
- `rest-api`: the admin health map reports the queue instead of Redis.
- `web-ui`: the CSP may allow inline scripts by hash as well as by nonce.

## Impact

- Code: `mnemosyne-backend/` is replaced by a Rust workspace; `mnemosyne-web/` changes its SvelteKit adapter and moves its response headers to the server.
- Database: additive tables only, so the Python release can still run against it for a rollback.
- Deployment: both compose files, the Dockerfile, CI, the justfile and `docs/deploy-coolify.md`. Images are built in CI and pulled by Coolify.
- Object storage: RustFS replaces MinIO, whose pinned image can no longer be pulled from Docker Hub. The store starts empty and the next full sync refills it.
