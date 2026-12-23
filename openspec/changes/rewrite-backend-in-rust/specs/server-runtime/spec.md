# Spec Delta

## Purpose

Defines how the Mnemosyne server runs: one process for all roles, bounded memory, safe adoption of an existing database, and continuity of stored data and credentials across releases.

## ADDED Requirements

### Requirement: Single server process
The system SHALL provide the REST API, the MCP server, the background worker and the web app from one server process. Operators SHALL be able to choose which of these roles a process runs, so that they can be split across processes later.

#### Scenario: Default start runs every role
- **WHEN** the server starts without a role selection
- **THEN** it SHALL serve the REST API, the MCP server and the web app on their configured ports and SHALL process background jobs

#### Scenario: Selected roles only
- **WHEN** the server starts with only the API role selected
- **THEN** it SHALL serve the REST API and SHALL NOT process background jobs or listen on the MCP or web ports

### Requirement: Requests stay responsive during syncs
Background syncs SHALL NOT make the REST API or the MCP server unavailable. A sync that fails or panics SHALL end only its own job.

#### Scenario: Health check during concurrent syncs
- **WHEN** the maximum number of concurrent syncs is running
- **THEN** `GET /api/v1/health` SHALL respond within one second

#### Scenario: A job crashes
- **WHEN** a sync job ends in an unexpected internal failure
- **THEN** the job SHALL be recorded as failed and the server SHALL keep serving requests and other jobs

### Requirement: Bounded server memory
The server process SHALL stay under 100 MiB of resident memory when idle with all roles running, and under 256 MiB while running the maximum number of concurrent syncs of the reference data set.

#### Scenario: Idle footprint
- **WHEN** the server has run every role for ten minutes without requests or jobs
- **THEN** its resident memory SHALL be below 100 MiB

#### Scenario: Footprint returns after syncs
- **WHEN** a full sync of the reference data set has finished and ten minutes have passed
- **THEN** its resident memory SHALL be below 150 MiB

### Requirement: Durable background jobs
Accepted background jobs SHALL survive a server restart. A job whose worker stopped SHALL be picked up again after its lease expires, and one job SHALL NOT run in two workers at the same time.

#### Scenario: Restart with queued jobs
- **WHEN** the server restarts while jobs are queued
- **THEN** the queued jobs SHALL run after the restart

#### Scenario: Worker stops during a job
- **WHEN** the server is killed while it runs a sync
- **THEN** the sync SHALL run again after its lease expires and its repository SHALL NOT stay locked

### Requirement: Existing database adoption
The server SHALL adopt a database created by the Python release at its final schema revision without rewriting or deleting existing rows. It SHALL refuse to start on any other earlier revision, naming the revision it found and the one it needs.

#### Scenario: Upgrade in place
- **WHEN** the server starts on a database at the final Python revision
- **THEN** it SHALL start and serve all existing repositories, documents, chunks, issues, pull requests, metrics and memories

#### Scenario: Unsupported revision
- **WHEN** the server starts on a database at an earlier Python revision
- **THEN** startup SHALL fail without changing the database, naming the found and required revisions

#### Scenario: Empty database
- **WHEN** the server starts on an empty database
- **THEN** it SHALL create the complete schema and start

#### Scenario: Rollback to the Python release
- **WHEN** the Python release starts on a database the server has adopted
- **THEN** it SHALL start and serve the existing data

### Requirement: Stored credentials stay valid
Credentials stored or issued before the upgrade SHALL keep working with the same configuration secrets.

#### Scenario: Existing API key
- **WHEN** a caller presents an API key created before the upgrade
- **THEN** it SHALL authenticate with the same organization scope and expiry

#### Scenario: Existing GitHub credential
- **WHEN** a sync uses a GitHub credential encrypted before the upgrade
- **THEN** the server SHALL decrypt it with the unchanged `TOKEN_ENCRYPTION_KEY`

#### Scenario: OAuth connector from before the upgrade
- **WHEN** an MCP client presents an OAuth token issued before the upgrade
- **THEN** the server SHALL answer 401 with the metadata the client needs to sign in again
