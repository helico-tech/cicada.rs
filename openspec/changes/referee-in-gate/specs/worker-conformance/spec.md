## ADDED Requirements

### Requirement: The App worker passes the referee

The workspace tests SHALL run the reference worker binary, an `App` worker over HTTP, through every scenario of the
referee by its command, and every rule SHALL pass.

#### Scenario: The worker command of an App changes

- **WHEN** a change makes `worker --server` of an `App` fail a scenario, for example by following redirects
- **THEN** `cargo test` fails

#### Scenario: A worker author tries the referee first

- **WHEN** an author runs `cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'`
- **THEN** every rule passes, and the report shows what a passing run looks like
