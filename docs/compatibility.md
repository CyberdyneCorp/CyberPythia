# Differences from the Python release

The Rust server keeps the paths, parameters, successful responses, database and environment
variables of the Python release. This page lists what is different on purpose.

## REST

### Errors

- Unknown paths (404), wrong methods (405) and unexpected failures (500) use the same error
  format as all other errors: `{"error": {"code", "message", "correlation_id"}}`.
- Validation messages (422) are sentences such as `token: must have at least 8 characters`. They
  no longer repeat the submitted value, which could be a credential.
- A failed request to GitHub answers 503 `upstream_unavailable` instead of 500.
- If the API key store cannot be reached, the answer is 503 instead of 500.

### Requests

- JSON types are strict: `"5"` is not a number and `"yes"` is not a boolean.
- A query parameter that is given twice is refused with 422.
- A path with an additional trailing slash answers 404 instead of redirecting.
- `kind: null` is accepted when recording a memory and means `note`.

### Rate limits

- Requests with a valid token count for that caller, not for the network address. Requests that
  are refused count for the address.
- The limit for language models (`RATE_LIMIT_LLM`) counts each endpoint for all repositories
  together. Python counted every repository separately.
- The audit log records refused credentials at most `RATE_LIMIT_DEFAULT` times per address, so that
  nobody can fill it from outside.

### Health

- `GET /api/v1/admin/health` reports `ok` or `error` for each component. The type of the error is
  only in the log.
- The components are `database`, `queue` and `object_storage`. The queue is in PostgreSQL, so there
  is no `redis`.

### API description

- `/docs` and `/redoc` are gone. `/openapi.json` remains.
- Reports that had no schema now have one, and the error format is described.
- Response fields that can be `null` are still always sent, but are not listed as `required`.
- `Page_RepositoryResponse_` and similar names have no trailing underscore.
- The two GitHub App callbacks are described as 303, which is what they always answered.

## MCP

The names, descriptions, arguments and results of the tools are the same.

- Every request is answered on its own, with JSON. There is no `mcp-session-id`, and `GET /mcp`
  answers 405 because there is no event stream to open.
- A request for a host that is not allowed answers 403 instead of 421. An origin must be listed in
  `FASTMCP_HTTP_ALLOWED_ORIGINS`, even when it is the address of the server itself.
- An empty list is the text `[]`. It used to have no text at all.
- Optional arguments are described as `"type": ["string", "null"]` instead of `anyOf`.
- Messages about invalid arguments have a new wording.
- An internal failure is reported without its cause, which is only in the log.

### Sign-in with OAuth

- **Clients that signed in with the Python release must connect again once.** Their registrations
  and tokens are not taken over. API keys and other tokens keep working.
- Registrations and sessions are stored in PostgreSQL and survive a restart.
- A signed-in user without the entitlement can connect, and each call answers
  `missing_entitlement`. Connecting used to fail with 401, which made clients sign in again.
- `/mcp` answers 503 instead of 401 while the identity provider cannot be reached.
- Redirect URIs with `http` are accepted for `localhost` and loopback addresses only.
- Clients have no secret: the registration answers `token_endpoint_auth_method: none`.
- Clients must register. The client id of Mnemosyne at the identity provider, and URLs as client
  ids, are not accepted.
- Using a refresh token again more than a minute after its first use ends the session.
- `POST /revoke` ends a session. `/.well-known/oauth-protected-resource` works without `/mcp` too.
- A request to `/authorize` with an invalid parameter shows an error page. It used to send the user
  to the address of the client, which anyone can register.
- `/authorize`, `/token` and the other endpoints accept `RATE_LIMIT_DEFAULT` requests per address,
  and `/register` 20 per minute. Clients that nobody signed in with are deleted after a day.
- Refused codes and refresh tokens answer 400 instead of 401, as RFC 6749 requires.

### Request bodies

- Requests to `/mcp` may have 256 KiB. Bodies there and at the webhook must arrive within 10
  seconds, and answer 408 otherwise.

## Web app

- The app is a static build inside the server and listens on port 3000 (`WEB_PORT`).
- Scripts in the page are allowed by their hash instead of a nonce for each response.
- Paths that are not a page answer 200 with the app, which shows its own "not found". Missing files
  below `/_app/` answer 404.
- The app gets only the four `PUBLIC_*` settings it uses. `PUBLIC_AUTH_ISSUER` and
  `PUBLIC_REQUIRED_ENTITLEMENT` follow the settings of the server when they are not set.

## Behavior

- Symbols found by name are sorted by line. Python returned them in no particular order.
- When GitHub still limits requests after three waits, the sync step fails as rate limited.
- A sync that cannot be started marks its job as failed instead of leaving it pending.
- Syncs that run when the server stops start over after the restart. They used to stay `running` and
  block later syncs of their repository.
- A sync that crashes or takes over an hour is recorded as `failed`. A job that has stopped the
  whole process five times is given up.
- The daily run happens once a day, even with several workers.
- A webhook can only affect repositories of the account or connection of its GitHub App
  installation. Others are ignored.
- An administrator who is limited to some organizations can only create API keys for those.
- While the identity provider cannot be reached, tokens signed with an unknown key answer 503
  instead of 401.
- With `AUTH_VALIDATION_MODE=introspect`, tokens for another audience are refused too.
- Only the JSON value `true` makes `is_admin` true in a token.
- Audit entries write `true` and `false` in lower case, and `mode=unchanged` when a selection does
  not change the mode. Entries that are too long for the database are shortened instead of lost.

## Environment variables

These variables are ignored: `REDIS_URL`, `SYNC_LOCK_TTL_SECONDS`, `STALE_ISSUE_DAYS`,
`STALE_PR_DAYS`, `APP_NAME`, `MCP_OAUTH_STORAGE_DIR` and `FORWARDED_ALLOW_IPS`.
`RATE_LIMIT_TRUSTED_PROXY_HOPS` decides which forwarded address is trusted.
