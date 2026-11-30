# worker-conformance Specification

## Purpose
The referee, `cicada-conformance`, judges a worker over HTTP in any language against the rules W1–W12 of ADR 0089.
It runs the worker's command once per scenario, plays the server side, and reports a verdict per rule.

## Requirements

### Requirement: The referee runs a worker per scenario

The referee SHALL run the given command once per scenario, with `CICADA_SERVER`, `CICADA_TOKEN` and `CICADA_NODE_ID`
set to its own address, a fresh token and a worker id, and SHALL end the command's process group when the scenario
ends.

#### Scenario: A worker in any language

- **WHEN** `cicada-conformance --command './my-worker'` runs
- **THEN** `./my-worker` starts once per scenario, reaches the referee at `CICADA_SERVER` with `CICADA_TOKEN`, and is
  stopped after each scenario

### Requirement: The referee judges the rules of ADR 0089

The referee SHALL judge each rule W1–W12 from the record of the calls it received, with time bounds in the worker's
favour, and SHALL report pass, fail or not applicable per rule, marking W8 and W12 as partly judged.

#### Scenario: A worker runs a handler past its lease

- **WHEN** the end probe of a `Sleep` arrives after the time the referee sent the granting answer plus the TTL
- **THEN** W1 fails, and the report names the scenario and the times

#### Scenario: A worker retries a completion with a new report

- **WHEN** a completion answered `503` is retried with other send ids
- **THEN** W4 fails

#### Scenario: A bad completion answer abandons only the turn

- **WHEN** a completion is answered with an unknown result
- **THEN** W6 and W8 pass when the worker releases nothing and completes that lease no more while it goes on leasing,
  and fail when it releases the turn or completes it again

#### Scenario: A worker without start-up code

- **WHEN** a worker makes no create, send or watch call
- **THEN** W12 is not applicable and does not fail the run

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

### Requirement: The Rust worker passes the referee

The workspace tests SHALL run the Rust worker over HTTP through every scenario, and every rule SHALL pass or be not
applicable.

#### Scenario: The referee or the worker changes

- **WHEN** a change makes the Rust worker fail a scenario
- **THEN** `cargo test` fails

### Requirement: The App worker passes the referee

The workspace tests SHALL run the reference worker binary, an `App` worker over HTTP, through every scenario of the
referee by its command, and every rule SHALL pass.

#### Scenario: The worker command of an App changes

- **WHEN** a change makes `worker --server` of an `App` fail a scenario, for example by following redirects
- **THEN** `cargo test` fails

#### Scenario: A worker author tries the referee first

- **WHEN** an author runs `cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'`
- **THEN** every rule passes, and the report shows what a passing run looks like
