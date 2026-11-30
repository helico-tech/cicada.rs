# Design

Grouped siblings (ADR 0083): this design covers `conformance-referee` and `referee-fault-scenarios`, one review, one
builder; both are archived together. It judges the rules W1–W12 of ADR 0089 (`worker-protocol-rules`) against the
conformance app of `fixtures/worker.json`.

## Context

A worker over HTTP is judged from outside: by a server that plays the protocol, records every call with the time it
arrived, and checks the record. `cicada::api` has the wire types of the lease routes and the actor API; `cicada` has
the canonical JSON and contract hashes. `cicada worker --server` reads `CICADA_SERVER`, `CICADA_TOKEN` and
`CICADA_NODE_ID`, and its HTTP client follows no redirects (`crates/cicada-app/src/config.rs`).

## Decisions

1. **A new crate `cicada-conformance`**, a library and the binary `cicada-conformance`, in the workspace version,
   `publish = false`, installed with `cargo install --git <repo> --tag vX.Y.Z cicada-conformance`. It depends on
   `cicada` (wire types, hashes), `axum`, `tokio`, `serde_json` and `clap`, all already in the workspace. Not taken: a
   subcommand of `cicada-app` (pulls the store into a test tool), a Docker image (owner's pick).
2. **The referee starts the worker, once per scenario.** `cicada-conformance --command '<shell command>'` binds
   `127.0.0.1:0`, makes a fresh token (64 random hex characters) and worker id, and runs the command under `sh -c` in
   a process group of its own with `CICADA_SERVER`, `CICADA_TOKEN` and `CICADA_NODE_ID` set, the names
   `cicada worker` reads; a port reads the same three. At the scenario's end it sends `SIGTERM` to the group, and
   `SIGKILL` after 5 s. Reason: scenarios that end in `Fatal` stop the worker, so each needs a fresh one, and a fresh
   process removes leftovers between scenarios. Not taken: the author starts the worker against a fixed URL (no
   restart between scenarios). The library takes a `Launcher` trait with three steps, start, stop (the stand-in for
   `SIGTERM`) and ended, implemented by the command and, for tests, by an in-process worker.
3. **Scenarios are Rust code**, each a script: what the referee answers per route and per call, and a judge over the
   record that gives a verdict for each rule it covers. Not taken: scenarios as data (needs an interpreter for timing
   and faults, more than the problem needs).
4. **The referee's server.** Per scenario: a registry that holds only `conformance.probe` with the hash of
   `fixtures/worker.json` (`GET /types`, `GET`/`PUT /types/{name}`), a queue of turns (actor, epoch, message, state) for
   `POST /leases`, and answers for renew, release and complete, by the script or by a default (renew keeps the TTL,
   release is `204`, complete is `Completed` for a report of the right shape); the actor API routes answer success.
   Every call is recorded: arrival time, method, path, whether the token matched, body. The probe routes of `Sleep`
   need no token and do not count for W11. Any other route is a `404` problem. Bodies use `cicada::api`'s types; a
   malformed answer is written as raw text.
5. **Real time, judged in the worker's favour.** TTLs are short (2 s unless a scenario says else). The referee cannot
   see the worker's clock, so its bound is the time it sent the granting or renewing answer plus the TTL; the worker's
   own deadline is earlier by its margin. W1 fails when a `Sleep` end probe or a completion arrives after that bound.
   W2 is judged from the grant until the completion is sent, with a TTL of 3 s: it fails when two renewals, or the
   grant and the first renewal, are more than TTL / 2 apart (the rule says TTL / 3; the rest is slack for slow
   machines). Two outcomes are told apart. *The worker stops* (a bad lease answer, `ContractMismatch`, `401` on a lease
   request: W6, W9, W10, W11): no lease request within 3 s, or the process ended. *The turn is abandoned* (a bad or
   final completion answer: W6): no release and no further completion of that lease, while leasing goes on. A failed
   renewal is neither: W2 retries it until the deadline. Each scenario has a time limit, 30 s by default; scenarios
   use their own port and process, so they can run at once (the self-test does).
6. **What the referee cannot see.** W8 is judged only where decoding shows (a malformed lease answer stops the
   worker, an unknown completion result abandons the turn), and W12 only by its calls (routes, bodies, token): what
   start-up code does with an error is the app's, so the classification of answers stays with `fixtures/status.json`.
   The report says "partly judged" for both. Bodies are compared as JSON values, never as bytes.
7. **The report.** JSON on stdout, or `--report <file>`, and one line per rule on stderr: `{"format": 1, "referee":
   "<version>", "rules": [{"id": "W1", "verdict": "pass" | "fail" | "not-applicable", "partly": bool, "scenarios":
   [{"name", "verdict", "detail"}]}]}`. A rule with a failing scenario fails; one no scenario reached is
   not-applicable (W12 for a worker without start-up code). Exit status 0 without a failure, 1 with one, 2 for a usage
   error or a worker that never called. `--only <scenario>` runs one.

## Scenarios

Normal (`conformance-referee`): `register` (W9, W11 on every call); `ping` (a `Returned` report, state `pings` + 1);
`send` (three sends in the report); `fail` (a `Failed` report); `renew` (TTL 2 s, `Sleep` 5 s: W2, and the end probe
before the bound: W1); `deadline` (renewals answered `503`, `Sleep` 10 s: no end probe and no completion after the
bound: W1); `bad-batch` in four variants (an unrequested type, two leases for one actor, more leases than asked, a TTL
of 0: no turn of the batch runs and the worker stops; releases are best effort, recorded but not required: W10);
`start-up` (the create and send of `app.start`: W12).

Faults (`referee-fault-scenarios`): `renew-retry` (one `503`, the retry within `min(heartbeat / 4, 1 s)` plus slack:
W2); `renew-silent` (renewals get no answer during a 10 s `Sleep`: they are retried, and no completion and no end
probe come after the bound: W1, W2, W7); `complete-retry` (`Send`, completion `503` once: the retried body equals the
first, send ids included: W4); `complete-silent` (the completion gets no answer: the worker cuts the call off itself,
releases nothing and completes nothing after the bound: W4, W7); `lease-lost` (the completion is answered `LeaseLost`:
the turn is abandoned: W6); `rejected` (`Fail`, answered `Rejected` with a valid non-retryable failure: the next
completion carries exactly that failure, then `Completed`: W5); `rejected-retryable` (a `Rejected` that carries a
retryable failure, a protocol error: the turn is abandoned: W5, W6); `cancel` (a cancel request in a renewal's answer
during `Sleep`: a `Cancelled` report and no end probe: W2); `malformed-lease` (a `200` that does not decode: the worker
stops, no turn runs: W6, W8); `unknown-variant` (a completion answer with an unknown result: the turn is abandoned:
W6, W8); `redirect` (a `307` on `POST /leases` to a recorded path that must stay unhit: W7); `unauthorized` (`401` on
`POST /leases`: no retry, the worker stops: W11); `contract-mismatch` (the worker stops: W9); `stop-during-sleep`
(`Sleep` 1.5 s, stop 0.5 s after the start probe, 10 s until the kill: the turn completes `Returned` or nothing, and
no release follows a `Returned` report: W3).

## Tests

- Judges: unit tests on built records, a passing and a failing record for every rule.
- Self-test: an integration test runs the Rust `Worker` over `ActorClient` in-process, with the conformance app in
  Rust in the test and an HTTP client like `cicada worker`'s (no redirects, a time limit per call), through every
  scenario at once; every rule passes or is not applicable. It runs in `cargo test` (about 30 s), so the gate covers
  it. If a scenario fails the Rust worker, the referee or the worker is wrong: the builder reports it.

## Docs

Handoff only, nothing blocks: a how-to for worker authors (implement the app of `fixtures/worker.json`, read the
three variables, install and run the referee, read the report); the referee case per rule for the rules table; a row
for `crates/cicada-conformance` in the map of `AGENTS.md`.
