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

## MODIFIED Requirements

### Requirement: The report and exit status suit any CI

The referee SHALL write a format-1 JSON report and SHALL exit with 0 when no rule fails, 1 when one fails and 2 for a
usage error or a worker that never called. Interrupted by SIGINT or SIGTERM, it SHALL stop every worker, write no
report and exit with 130 or 143.

#### Scenario: A failing rule fails the CI job

- **WHEN** any rule fails
- **THEN** the exit status is 1 and the report lists the failing scenarios with their details

#### Scenario: A CI job is cancelled

- **WHEN** the referee gets SIGTERM during a run
- **THEN** every worker's process group is gone, no report is written and the exit status is 143
