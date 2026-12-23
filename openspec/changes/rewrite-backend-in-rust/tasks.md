# Tasks

## 1. Parity baseline from the Python release

- [ ] 1.1 Save `/openapi.json`, the MCP `tools/list` result and an inventory of environment variables as snapshots; verify a second run gives identical files
- [ ] 1.2 Write the fixture exporter for the domain services (chunker, classifier, importance, path policy, secret scan, OpenSpec parser, metrics, health, readiness, delivery, signed state, key hashing, fallback embedding); verify every service has normal, empty and non-ASCII cases
- [ ] 1.3 Add a `--server-binary` option to the BDD suite; verify the suite still passes against Python
- [ ] 1.4 Write the comparison tool for REST and MCP; verify Python against Python reports no differences and an injected change is reported

## 2. Workspace and CI

- [ ] 2.1 Create the `mnemosyne-server/` workspace with the three crates, pinned toolchain and lint settings; verify `cargo clippy -- -D warnings` and `cargo test` pass
- [ ] 2.2 Port the configuration with the same variable names, defaults and production checks; verify tests cover each missing secret and unsafe URL
- [ ] 2.3 Add Rust jobs to CI (format, clippy, tests with PostgreSQL, `cargo audit`, 90% line coverage); verify they pass on the branch

## 3. Domain and use cases

- [ ] 3.1 Port entities, value objects and organization scoping, failing closed when no scope is set; verify the ported scope tests pass
- [ ] 3.2 Port the domain services; verify every fixture from 1.2 matches
- [ ] 3.3 Port the use cases against in-memory ports; verify the ported application tests pass

## 4. PostgreSQL

- [ ] 4.1 Create the baseline from an upgraded 0010 database; verify its schema dump equals the Alembic result
- [ ] 4.2 Implement adoption, empty-database setup and refusal of other revisions; verify a test for each case, and that Python starts on an adopted database
- [ ] 4.3 Port the repositories with metrics queries that skip bodies; verify the ported persistence tests pass
- [ ] 4.4 Port vector search and embedding storage; verify results match Python on a seeded database and ten repeated queries keep their plan
- [ ] 4.5 Implement the job queue, leases, repository lock and daily claim; verify tests for restart, killed worker, duplicate sync and two workers

## 5. External services

- [ ] 5.1 Port Fernet encryption and signed state; verify values created by Python decrypt and verify in Rust, and the reverse
- [ ] 5.2 Port JWKS and introspection validation; verify tests for refetch throttling, audience, forced introspection and Pyloros service tokens
- [ ] 5.3 Port the GitHub client and App authentication with page-by-page reads; verify the ported client tests, including the refused off-host pagination link
- [ ] 5.4 Port OpenAI, object storage, the URL guard and the alert webhook; verify their ported tests pass, with object storage tested against RustFS

## 6. REST API

- [ ] 6.1 Port authentication extractors, the error format and rate limiting; verify tests for each caller type and for forwarded client addresses
- [ ] 6.2 Port all routes; verify the OpenAPI document matches the snapshot apart from documented differences
- [ ] 6.3 Run the comparison tool on REST; verify no undocumented difference and record accepted ones in `docs/compatibility.md`

## 7. MCP server

- [ ] 7.1 Port the tools behind one authentication layer with host and origin checks; verify `tools/list` matches the snapshot and an unauthenticated call to every tool is refused
- [ ] 7.2 Port the OAuth proxy with PostgreSQL state; verify tests for redirect matching, PKCE, consent, single-use codes, refresh rotation, revocation and the disabled flag
- [ ] 7.3 Run the comparison tool on every tool, and connect Claude Code and the MCP Inspector; verify both connect and no undocumented difference remains
- [ ] 7.4 Update `docs/mcp-consumers.md` with the one-time reconnect; verify its connection commands work as written

## 8. Worker and web app

- [ ] 8.1 Port sync, webhook, discovery, daily run, digest and retention jobs; verify the ported tests and the BDD sync feature pass
- [ ] 8.2 Switch the web app to `adapter-static` and serve it with runtime settings and security headers; verify the Playwright suite passes against the binary and the CSP has no `'unsafe-inline'` in `script-src`

## 9. Packaging and full checks

- [ ] 9.1 Add the image, the `healthcheck` command and the CI publishing job, replace both compose files, and pin RustFS; verify a clean machine starts the stack from an empty database
- [ ] 9.2 Add a memory test with a reference data set; verify the limits in the `server-runtime` spec
- [ ] 9.3 Run the BDD suite against the binary; verify every scenario passes
- [ ] 9.4 Measure cognitive complexity; verify functions stay at or below 15, or are listed with a reason
- [ ] 9.5 Review the authentication, OAuth and organization-scoping code for security; verify every finding is fixed or accepted by the owner
- [ ] 9.6 Update the README, justfile, `docs/deploy-coolify.md` and `docs/backup-dr.md` with the upgrade and rollback steps; verify the documented commands run as written

## 10. Cutover (each production step needs the owner's approval)

- [ ] 10.1 Rehearse on a copy of the production database; verify adoption, comparison, a full sync and the memory limits
- [ ] 10.2 Take a production dump and restore it elsewhere; verify row counts match
- [ ] 10.3 Deploy and map the domains; verify health, web sign-in, API key, MCP call, one sync and a claude.ai connector
- [ ] 10.4 After a week with daily syncs, record memory before and after, then delete `mnemosyne-backend/` and the unused volumes; verify CI passes without Python

## Workflow follow-up

- Archive the change after cutover.
- Propose replacing the OAuth proxy with Pyloros client registration.
