# Spec Delta

## MODIFIED Requirements

### Requirement: MCP server deployment
The system SHALL serve MCP on its own listener, separate from the REST API listener, sharing the same domain layer, database, and auth capability. The server SHALL use a network transport (streamable HTTP) and SHALL authenticate callers with CyberdyneAuth bearer tokens per the auth capability.

#### Scenario: Unauthenticated MCP client
- **WHEN** an MCP client connects without a valid bearer token
- **THEN** tool invocations SHALL be rejected with an authentication error
