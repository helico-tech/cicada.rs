## ADDED Requirements

### Requirement: A client node lookup keeps its node ID in a single path segment

The Rust client's node lookup SHALL reject a node ID equal to `.` or `..` with `ClientError::Invalid`
before making a request. It SHALL keep the configured base path and encode other node IDs as one segment.

#### Scenario: A dot segment under a base path

- **WHEN** a caller looks up either `.` or `..` under `/api`
- **THEN** both lookups return Invalid and the server receives no request

#### Scenario: A node ID contains punctuation

- **WHEN** a caller under `/api` looks up `n.2/a` or the literal characters `%2E`
- **THEN** the server receives `/api/nodes/n.2%2Fa` or `/api/nodes/%252E` respectively
