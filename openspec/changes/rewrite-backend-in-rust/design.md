# Design

## Context

See `proposal.md` for motivation. The backend has 14.8k lines of Python in four layers (domain, application, infrastructure, interfaces), 76 REST routes, about 60 MCP tools and 10 Alembic revisions.

Memory in MiB. "Fresh stack" was measured locally on 2026-12-23 with `compose.coolify.yaml`, an empty database and no traffic.

| Container | Fresh stack | Production |
| --- | --- | --- |
| worker | 85 | 669 |
| api | 108 | 376 |
| mcp | 117 | 202 |
| minio | 144 | about 600 together with postgres and redis |
| postgres | 37 | (see above) |
| redis | 20 | (see above) |
| web | 16 | not reported |

The Python containers grow about four times over with real data. The cause has not been profiled. Likely contributors are whole-repository lists (issue and PR bodies, file trees, documents loaded for metrics) and an allocator that does not return freed memory.

Production facts that constrain the design:

- `MCP_OAUTH_ENABLED=true` and `AUTH_VALIDATION_MODE=jwks`.
- Pyloros has served the auth host since 2026-12-22. It signs user and service tokens with RS256 under the published key, and the issuer is the auth host's URL.
- Service tokens carry `sub = client:<id>`, `type = service`, no `orgs` and no `entitlements`.

## Goals / Non-Goals

**Goals:**
- Same behavior as the Python release, shown by running both against the same inputs.
- One binary and one image.
- A rollback that needs only the previous image.

**Non-Goals:**
- New features, or a redesign of the endpoints or the UI.
- Vector indexes or changes to retrieval quality.
- Splitting the server into several replicas.

## Decisions

### D1. Workspace of three crates, in the existing layers

- `mnemosyne-core`: domain, use cases and port traits. No I/O dependencies.
- `mnemosyne-postgres`: repositories, vector search, queue, locks, migrations.
- `mnemosyne-server`: REST, MCP, web, GitHub, auth, OpenAI and object-storage adapters, configuration, binary.

This keeps sqlx out of the crate that changes most. *Alternatives:* one crate (Pyloros), which has slower rebuilds and no enforced layering; many crates (rustdrive has 27), which is too much structure for this size.

The workspace is developed in `mnemosyne-server/` next to `mnemosyne-backend/`, because parity tests need both. The Python code is deleted after cutover.

### D2. Same stack as Pyloros and rustdrive

axum 0.8, tokio, sqlx 0.9, reqwest with rustls, jsonwebtoken 12, utoipa for OpenAPI, tracing. The team already runs and upgrades these. OpenAI needs two endpoints, so it is called through reqwest without an SDK.

### D3. One process with roles

`mnemosyne serve --role api,mcp,worker,web` runs all roles by default, on the current ports 8000, 8100 and 3000. Each job runs in its own task, so a panic ends one job. CPU-heavy steps (chunking, secret scan, metrics) run on the blocking pool.

*Trade-off:* an out-of-memory kill now takes down the API too. A container memory limit, streaming (D6) and the role switch cover this: the worker can move to its own container without a code change.

### D4. PostgreSQL queue and locks; Redis removed

A new `jobs` table, claimed with `FOR UPDATE SKIP LOCKED`, with lease, heartbeat, attempt count and `run_at` for staggered jobs. A running job holds its repository through a unique partial index on that table, so a second sync of the repository waits, and a crash or timeout cannot leave a lock behind. At startup the worker fails syncs that are recorded as active but not queued, such as those left in Redis at cutover; they would otherwise block their repository. The daily run is claimed by inserting its date under a unique key, so it runs once per day even with several workers.

*Alternative:* keep Redis. It costs 20 MiB and one container, and arq's pickled jobs cannot be read from Rust, so a new format is needed anyway. rustdrive uses the same PostgreSQL pattern and would choose it again.

Limits stay at 4 concurrent jobs and one hour per job.

### D5. MCP with `rmcp`, stateless streamable HTTP

rustdrive runs this setup with JSON responses and no session ID. Authentication runs in one layer before any tool, as the auth spec requires. `FASTMCP_HTTP_ALLOWED_HOSTS` and `FASTMCP_HTTP_ALLOWED_ORIGINS` keep their names and stay enforced.

FastMCP wraps list results as `{"result": [...]}` in structured content and derives input schemas from Python signatures. Both are visible to clients, so a snapshot of `tools/list` and of every tool's result is taken from Python and compared.

### D6. Stream instead of collecting

- GitHub pages are normalized and written page by page.
- Metrics queries select only the columns they use, never bodies or document content.
- File contents are fetched, processed and dropped one at a time.
- Embedding requests are sent in bounded batches.

The default allocator is used first, as in Pyloros. jemalloc is added only if the memory test in task 9.2 fails, because it adds a C build.

### D7. Schema adoption

The baseline migration is generated from the schema that Alembic revision 0010 produces on an upgraded database, not from the models. At startup, under an advisory lock:

- `alembic_version` is `0010`: record the baseline as applied, then run newer migrations.
- No tables: run everything.
- Anything else: stop with the found and required revisions.

`alembic_version` is left in place and new migrations only add tables. The Python release can therefore start again on the same database.

### D8. OAuth proxy ported, not dropped

Pyloros supports dynamic client registration, which would make the proxy unnecessary. It cannot be used yet: its redirect allowlist lacks claude.ai, Mnemosyne's `/mcp` is not in its resource registry, and nobody has tested a claude.ai connector against it. The proxy is live in production, so it is ported.

The port covers what the spec requires: metadata, registration, authorization with PKCE, consent page, callback, token and refresh, revocation. FastMCP's client-ID metadata documents and other options are left out.

State moves from encrypted files to PostgreSQL. Tokens are stored as hashes; upstream tokens are encrypted with a key derived from `TOKEN_ENCRYPTION_KEY`. Existing registrations are not imported, because the file format belongs to FastMCP. Connectors sign in again once.

Removing the proxy in favor of Pyloros is a follow-up change.

### D9. RustFS replaces MinIO

Raw GitHub payloads are still written to S3-compatible storage under the same keys. `minio/minio` now returns 404 on Docker Hub, so the image has to change. The owner chose RustFS: rustdrive already runs it, at about 30 MiB, and it is pinned by the same digest.

No data is copied. Every snapshot has a fixed key per repository and each sync overwrites it, and no code reads snapshots back, so the first full sync refills an empty store. The MinIO volume is kept until the end of the rollback period.

The settings keep their `MINIO_*` names, so the deployed variables stay valid. The server creates the bucket when it is missing, as today.

*Alternatives:* `pgsty/minio` reads the old volume but is a third-party build and uses more memory; dropping snapshots removes a specified audit feature.

### D10. Web app embedded in the binary

`adapter-static` with an `index.html` fallback, embedded at build time. The app reads its settings from `$env/dynamic/public`, which SvelteKit loads from `/_app/env.js`; the server generates that file from the same `PUBLIC_*` variables. If the static build does not support this, the app fetches `/config.json` instead, as rustdrive does.

The server sets the CSP and the other security headers. It computes the hash of each inline script in `index.html` at startup.

### D11. Parity is tested against the running Python release

1. **Fixtures:** a script runs the Python domain services over a fixed set of inputs and saves inputs and outputs as JSON. Rust tests replay them.
2. **Black box:** the existing BDD suite starts its servers as subprocesses. It gets an option to start the Rust binary instead.
3. **Comparison:** a tool sends the same requests to both releases over one copied database and compares status, body and selected headers, plus every MCP tool.

Known traps:

| Python behavior | Risk in Rust |
| --- | --- |
| Slices such as `[:400]` and `[:16000]` count characters | Byte slicing panics or cuts differently |
| REST dates end in `Z`, MCP dates in `+00:00` | One serializer for both would be wrong |
| Fernet, HKDF and BLAKE2b-64 values are stored or signed | Any difference breaks credentials or search |
| The C function pattern uses a negative lookahead | The `regex` crate has none; test the keyword separately |
| `splitlines()` splits on more than `\n` | Chunk borders and hashes would change |
| Whole floats print as `1.0` | Integers would change the JSON |

### D12. Images are built in CI

GitHub Actions builds the image with cargo-chef and pushes it to GHCR; Coolify pulls it by digest. Compiling Rust on the Coolify server would compete with the running applications. The runtime image is distroless and non-root. It has no shell, so the binary provides `mnemosyne healthcheck`.

## Risks / Trade-offs

- [A behavior difference is missed] → Three layers of parity tests, with the final comparison on a copy of production data. Accepted differences are listed in `docs/compatibility.md`.
- [The OAuth proxy is security-critical and hand-written] → Tests for redirect matching, PKCE, single-use codes, consent and refresh rotation; a separate security review; a real claude.ai sign-in before cutover.
- [PostgreSQL switches to a generic plan after five uses and vector search slows down] → Repeat each vector query more than five times in tests, and check the plan.
- [One process means one failure domain] → Memory limit, per-job isolation, role switch (D3).
- [Python and Rust workers run at the same time and sync twice] → The Python release is stopped before the new one starts.
- [PostgreSQL keeps its current memory] → Outside this change. Tuning it is separate work.
- [RustFS runs on one disk without redundancy] → Same as MinIO today, and the next sync rebuilds the snapshots.

## Migration Plan

1. Rehearse on a copy of the production database: adopt, compare, run a full sync, measure memory.
2. Take a dump and prove that it restores.
3. In a quiet period, stop the Python containers and deploy the new image with the same variables and the existing PostgreSQL volume.
4. Map the three domains to the one service, with ports 8000, 8100 and 3000.
5. Check health, a web sign-in, an API key, an MCP call, one sync and a claude.ai connector.
6. Watch memory and errors for a week that includes the daily syncs. Then delete the Python code and the Redis volume.

**Rollback:** deploy the previous image and compose file, and restore the domain mapping. The database needs no change. Syncs still queued in PostgreSQL must first be marked as failed (`UPDATE sync_jobs SET status = 'failed' WHERE status IN ('pending', 'running')`), because the Python release refuses to sync a repository with an active job; the next daily sync then covers them. The Redis, MinIO and OAuth volumes are kept until step 6 so the Python release finds its state.

Steps 2 to 6 change production, and each needs the owner's approval.
