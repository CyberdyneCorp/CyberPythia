# Deploying Mnemosyne on Coolify

Follows the house conventions from cyberdynedao `docs/deploy-coolify.md` and
CyberdyneAuth `compose.coolify.yaml`.

Three containers: `mnemosyne` (REST API, MCP server, worker and web app in one process), `postgres`
and `rustfs` (raw GitHub payloads).

## 1. Create the resource

Coolify → New Resource → **Docker Compose** → this repository, compose file
`compose.coolify.yaml`.

The image is built by GitHub Actions, not on the Coolify server. Every push to `main` publishes one;
the summary of the workflow run **Publish image** prints the line for `MNEMOSYNE_IMAGE`. The
package must be public, or the server signed in to `ghcr.io`.

## 2. Environment variables

| Variable | Value | Secret |
| --- | --- | --- |
| `MNEMOSYNE_IMAGE` | `ghcr.io/cyberdynecorp/mnemosyne:<commit>@sha256:…` | |
| `POSTGRES_PASSWORD` | strong random; it becomes part of a URL, so only letters, digits, `-` and `_` | 🔒 |
| `MINIO_ROOT_PASSWORD` | strong random | 🔒 |
| `TOKEN_ENCRYPTION_KEY` | `openssl rand -base64 32 \| tr '+/' '-_'` | 🔒 |
| `CYBERDYNEAUTH_ISSUER` | `https://auth.backend.coolify.cyberdynecorp.ai` | |
| `CYBERDYNEAUTH_CLIENT_ID` | backend service client id | |
| `CYBERDYNEAUTH_CLIENT_SECRET` | its secret | 🔒 |
| `OPENAI_API_KEY` | embeddings + ask (optional → degraded mode) | 🔒 |
| `PUBLIC_API_BASE_URL` | `https://mnemosyne.backend.<domain>` | |
| `PUBLIC_AUTH_CLIENT_ID` | `mnemosyne-web` | |
| `SCHEDULED_SYNC_ENABLED` | `true` (default) — daily full re-sync of all enabled repos | |
| `SCHEDULED_SYNC_HOUR` | UTC hour for the daily sync (default `3`) | |
| `SCHEDULED_SYNC_MINUTE` | minute of that hour (default `0`) | |
| `SCHEDULED_DISCOVERY_ENABLED` | `true` (default) — daily re-discovery before the sync | |
| `AUTO_ENABLE_NEW_REPOS` | `true` (default) — auto-enable newly-seen non-archived repos | |
| `AUTO_ENABLE_MODE` | indexing mode for auto-enabled repos (default `project_intelligence`) | |
| `AUTO_ENABLE_ARCHIVED` | `false` (default) — skip archived repos when auto-enabling | |
| `DEFAULT_ORG_SYNC_ENABLED` | `true` (default) — a newly-discovered org syncs unless toggled off | |
| `SCHEDULED_SYNC_STAGGER_SECONDS` | defer between successive nightly enqueues (default `5.0`) | |
| `GITHUB_RATE_LIMIT_MAX_WAIT_SECONDS` | cap on in-request rate-limit wait; beyond it, fail fast (default `60`) | |
| `RATE_LIMIT_TRUSTED_PROXY_HOPS` | reverse proxies in front of the API — Coolify = `1` (default); raise if extra LBs/proxies sit in front; `0` only if directly internet-facing | |
| `HISTORY_RETENTION_DAYS` | delete metrics/readiness snapshots older than N days on the daily run (default `365`; `0` = keep all) | |

## Request rate limiting behind the proxy

Per-caller/IP rate limiting (issue #56) is **on by default**. Authenticated calls are keyed by
the verified token subject; unauthenticated `/webhooks/github` and `/health` traffic is keyed by
the **real client IP**. **`RATE_LIMIT_TRUSTED_PROXY_HOPS`** (default `1`) picks that address out of
`X-Forwarded-For`: only the right-most entries added by trusted proxies are honoured, so a
client-supplied header can't be used to escape the limit. With a wrong value, GitHub webhooks and
health probes share one bucket and start getting `429`.

## Scheduled daily sync

The worker runs once per day (default **03:00 UTC**) and enqueues a
full sync for every **enabled** repository, so metrics, health, delivery analytics, and the
metrics time-series refresh at least daily even without webhooks. It reuses the normal sync
pipeline: a repo already syncing is skipped, at most four syncs run at the
same time, and one repo failing does not stop the rest. Set
`SCHEDULED_SYNC_ENABLED=false` to turn it off, or change the hour/minute. It logs
`daily run finished` with the counts on each run.

Before the sync, the same daily job re-runs **discovery** for every connection and
**auto-enables newly-appearing non-archived repositories** in `AUTO_ENABLE_MODE` (default
`project_intelligence` — docs/OpenSpec/issues/PRs/metrics, no source embeddings, cheap at
scale). It only enables repos whose GitHub id was **not seen before**, so a repository an admin
has manually **disabled is never re-enabled**. Turn it off with `AUTO_ENABLE_NEW_REPOS=false`
(or `SCHEDULED_DISCOVERY_ENABLED=false` to skip discovery entirely). Enabling the *existing*
already-discovered repos is a separate one-time admin action (bulk `PATCH /api/v1/repos/{id}`
with `{"enabled": true, "indexing_mode": "project_intelligence"}`).

**Watching the runs.** Two admin-only endpoints surface sync activity:
`GET /api/v1/admin/sync-runs` lists each nightly run's summary (discovered / newly-enabled /
enqueued / skipped / failed, with timestamps), and `GET /api/v1/admin/sync-jobs` lists recent
per-repository sync jobs with status, trigger, times, and any failed-step error text — so a
rate-limited or otherwise failed repo, and its reason, is visible.

**Rate-limit resilience.** The nightly fan-out **staggers** its enqueues
(`SCHEDULED_SYNC_STAGGER_SECONDS`, default 5s apart) to smooth the request rate, and the GitHub
client **bounds** how long a single call waits on a rate limit: it honours `Retry-After` and
`X-RateLimit-Reset` up to `GITHUB_RATE_LIMIT_MAX_WAIT_SECONDS` (default 60s), then **fails that
call fast** so the worker slot is freed and the repo is retried on the next daily run — rather
than blocking a slot for up to an hour. On a large enabled set this trades one repo's freshness
for completing the overall run; the durable capacity fix is an org fine-grained PAT or GitHub App
(higher hourly limits).

**History retention.** The metrics and readiness time-series append ~1 row per repo per day, so
without pruning they grow unbounded. After each nightly run the worker deletes snapshots older than
`HISTORY_RETENTION_DAYS` (default 365) from both series. Pruning is best-effort — a failure is logged
and never aborts the run — and runs off the request path. Set `HISTORY_RETENTION_DAYS=0` to keep all
history.

## 3. Domains

All three belong to the service `mnemosyne`. Set each domain **with its port**, so that Coolify
routes to that port of the container:

| Domain | Serves |
| --- | --- |
| `https://mnemosyne.backend.<domain>:8000` | REST API |
| `https://mnemosyne.mcp.<domain>:8100` | MCP |
| `https://mnemosyne.<domain>:3000` | web app |

If the MCP domain differs from the default, also set
`FASTMCP_HTTP_ALLOWED_HOSTS='["mnemosyne.mcp.<domain>"]'` and
`FASTMCP_HTTP_ALLOWED_ORIGINS='["https://mnemosyne.mcp.<domain>"]'`: requests for other hosts, or
from web pages of other origins, are refused with 403.

The server migrates the database when it starts.

### One-click MCP OAuth (optional, off by default)

To let `claude.ai` / Claude Desktop connect with no hand-pasted token, enable the
OAuth sign-in (bridges to CyberdyneAuth, which lacks DCR):

1. Provision a CyberdyneAuth confidential client `mnemosyne-mcp` —
   `grant_types: [authorization_code, refresh_token]`,
   `allowed_audiences: ["mnemosyne"]`, redirect URI
   `https://mnemosyne.mcp.<domain>/auth/callback`.
2. Set `MCP_OAUTH_ENABLED=true`,
   `MCP_OAUTH_PUBLIC_BASE_URL=https://mnemosyne.mcp.<domain>`,
   `MCP_OAUTH_CLIENT_ID`, `MCP_OAUTH_CLIENT_SECRET` (🔒).

When enabled the server serves `/.well-known/oauth-authorization-server`,
`/.well-known/oauth-protected-resource/mcp`, `/register` (DCR), `/authorize`,
`/consent`, `/token`, `/revoke` and `/auth/callback`. Registrations and sessions are in PostgreSQL. API-key (`mnem_…`) and direct-bearer auth keep
working unchanged. The logged-in user must hold the `mnemosyne` entitlement.

## 4. First deployment

1. Deploy; wait until `GET /api/v1/health` returns `"status": "ok"`. This public
   probe returns the overall status only; per-component reachability is available
   to admins at `GET /api/v1/admin/health`.
2. Register the OAuth clients + `mnemosyne` entitlement in CyberdyneAuth
   ([auth-integration.md](auth-integration.md)); update the web client's
   `redirect_uris` with the production callback URL.
3. Sign in to the dashboard as an admin, register the read-only GitHub PAT,
   run discovery, enable pilot repositories, trigger the first syncs.
4. Run the staging BDD suite:

   ```bash
   STAGING_AUTH_ISSUER=https://auth.backend.coolify.cyberdynecorp.ai \
   STAGING_AUTH_CLIENT_ID=<bdd-client> \
   STAGING_AUTH_CLIENT_SECRET=<secret> \
   STAGING_MCP_URL=https://mnemosyne-mcp.<domain> \
   just test-bdd-staging   # STAGING_SERVER_URL=https://mnemosyne.backend.<domain>
   ```

## 5. Upgrade from the Python release

The server takes over the existing database; nothing is copied. Old and new must never run at the
same time, because both would sync.

1. **Back up** the database and prove that the dump restores ([backup-dr.md](backup-dr.md)).
2. In a quiet period, wait until `GET /api/v1/admin/sync-jobs` shows no `running` job, then stop the
   application in Coolify.
3. Set `MNEMOSYNE_IMAGE`, switch to the new `compose.coolify.yaml`, and move the three domains to
   `mnemosyne` with their ports. Keep all other variables. `REDIS_URL`, `FORWARDED_ALLOW_IPS` and
   `MCP_OAUTH_STORAGE_DIR` are no longer used.
4. Deploy. The log says `adopting the database of the Python release`. A database at another revision
   than `0010` is refused unchanged: deploy the last Python release first.
5. Check: `/api/v1/health`, a sign-in on the web app, an API key, an MCP call and one sync. OAuth
   connectors such as claude.ai must [connect again once](mcp-consumers.md).

With auto-deploy, merging a change of `compose.coolify.yaml` deploys it at once: set
`MNEMOSYNE_IMAGE` and take the backup before.

Coolify accepts domains only for services it has already read from the compose file. On the first
deployment with the new file it drops the three old domains. Set them on `mnemosyne` after that, and
deploy again; the server is not reachable in between.

Object storage starts empty. The next full sync fills it; nothing reads the old files. Do not
delete the volumes `redis_data`, `minio_data` and `mcp_oauth_data` until you no longer want to roll
back.

### Roll back

1. Stop the application, then mark the syncs that Python does not know as failed. Otherwise it
   refuses to sync those repositories:

   ```bash
   docker exec <postgres container> psql -U mnemosyne -d mnemosyne \
     -c "UPDATE sync_jobs SET status = 'failed' WHERE status IN ('pending', 'running')"
   ```

2. Restore the previous `compose.coolify.yaml` and domains, and deploy. The database needs no other
   change: the server only adds tables, which Python ignores.

### Between versions of the server

Set `MNEMOSYNE_IMAGE` and deploy. To go back, set the previous value. After a version with a new
migration, an older image refuses to start; restore the backup in that case.

## Backup & DR

Postgres holds all irreplaceable state (encrypted GitHub credentials, agent
memories, metrics/readiness time-series). Enable a Coolify scheduled backup of
`postgres` to S3 (daily, retention ≥ 14d), store `TOKEN_ENCRYPTION_KEY`
in a secrets manager separate from the backups, and know the restore procedure —
all in [backup-dr.md](backup-dr.md). Manual backup/restore: `just backup` /
`just restore <dump>`.
