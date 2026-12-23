# Spec Delta

## MODIFIED Requirements

### Requirement: Sync orchestration
The system SHALL run repository syncs as asynchronous jobs on a durable queue processed by a background worker. A sync SHALL be idempotent, SHALL hold a per-repository lock preventing concurrent syncs of the same repository, SHALL record per-step progress and status (`pending`, `running`, `succeeded`, `failed`), and SHALL respect GitHub rate limits with backoff.

Steps SHALL be classified as **essential** (metadata, docs, OpenSpec, issues, pull requests, file tree, metrics) or **best-effort** (source code, embeddings). The job outcome SHALL be `succeeded` when all steps succeed, `failed` when any essential step fails, and `degraded` when only best-effort steps fail. The repository's `last_synced_at` SHALL advance whenever all essential steps succeed (i.e. for both `succeeded` and `degraded` jobs), so an enrichment failure does not leave a repository looking un-synced. Failed steps SHALL be recorded per-step in every case.

#### Scenario: Concurrent sync requests
- **WHEN** a sync is triggered for a repository that already has a running sync
- **THEN** the second request SHALL be rejected or coalesced, and only one sync SHALL run

#### Scenario: Essential step failure fails the job
- **WHEN** an essential step (e.g. issues fetch) fails after other steps succeeded
- **THEN** the job SHALL record the failed step, the status SHALL be `failed`, `last_synced_at` SHALL NOT advance, and successful steps' data SHALL be retained

#### Scenario: Best-effort step failure degrades the job
- **WHEN** only best-effort steps (source code and/or embeddings) fail and all essential steps succeed
- **THEN** the status SHALL be `degraded`, `last_synced_at` SHALL advance, and the failed steps SHALL be recorded

#### Scenario: Rate limit reached
- **WHEN** GitHub returns rate-limit exhaustion during a sync
- **THEN** the worker SHALL pause and resume after the reset time rather than failing the job

### Requirement: Raw payload snapshots
The system SHALL store raw GitHub API payloads (repository metadata, issues pages, PR pages, trees) in S3-compatible object storage keyed by repository, for auditability and reprocessing. Object-storage keys SHALL be constrained to their intended prefix: a key containing a `..` path-traversal segment SHALL be rejected rather than written.

#### Scenario: Sync stores raw payloads
- **WHEN** any sync step fetches GitHub data
- **THEN** the raw response payload SHALL be persisted to object storage before normalization

#### Scenario: Traversing object key rejected
- **WHEN** a raw-snapshot key would contain a `..` traversal segment (e.g. from a malformed repository full name)
- **THEN** the write SHALL be rejected and no object SHALL be persisted outside the intended prefix
