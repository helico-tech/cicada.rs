# Docs handoff for conformance-referee

Grouped with `referee-fault-scenarios` (ADR 0083): one handoff for both changes.

Version: 0.29.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- A new workspace crate, `crates/cicada-conformance` (library and the binary `cicada-conformance`, `publish = false`),
  the *referee* of a worker over HTTP. Install: `cargo install --git https://github.com/helico-tech/cicada.rs --tag
  v0.29.1 cicada-conformance`.
- `cicada-conformance --command '<shell command>' [--report <file>] [--only <scenario>]`:
  - runs the command once per scenario under `sh -c`, in a process group of its own, with `CICADA_SERVER` (the
    referee's URL for that scenario, `http://127.0.0.1:<port>`), `CICADA_TOKEN` (64 random hex characters) and
    `CICADA_NODE_ID` (a fresh worker id); the worker's stdout and stderr go to the referee's stderr. At the scenario's
    end the group gets `SIGTERM`, and `SIGKILL` 5 s later unless the group is empty by then (the worker counts as
    ended only when every process of its group is gone, so `cd x && ./w` or `npm start` get the same 5 s);
  - on `SIGINT` or `SIGTERM` the referee kills every worker's group and exits with 130 or 143, without a report;
  - serves per scenario: `GET /types`, `GET`/`PUT /types/{name}` (a registry that holds only `conformance.probe` with
    the hash of `fixtures/worker.json`; another contract under that name is `409 contract-conflict`), the four lease
    routes, the actor API routes (`PUT /actors/{address}`, `POST /actors/{address}/messages`, `PUT /watches`, all
    answered with success) and the probe routes of `Sleep` (`POST <probe>/start`, `<probe>/end`; no token needed);
    any other route is a `404` problem;
  - records every call (arrival time, method, path, whether the token matched, body, answer) and judges the record;
  - writes the report as JSON to stdout or `--report`, and one line per rule to stderr; exit status 0 when no rule
    fails, 1 when one fails, 2 for a usage error (also an unknown `--only` name) or a worker that never called.
- The report, format 1: `{"format": 1, "referee": "<version>", "rules": [{"id": "W1", "verdict": "pass" | "fail" |
  "not-applicable", "partly": bool, "scenarios": [{"name", "verdict", "detail"}]}]}`, every rule W1–W12 in order. A
  rule with a failing scenario fails; one no scenario judged is not applicable. `partly` is true for W8 and W12.
- Timing: real time, judged in the worker's favour. The bound of a lease is the time the referee *sent* the granting or
  renewing answer plus the TTL (later than the worker's own deadline by its margin). TTLs are 2 s, 3 s in `renew`.
  "The worker stops" = no lease request within 3 s of the answer, or the process ended. "The turn is abandoned" = no
  release and no further completion of that lease, while a lease request comes more than 0.5 s after the answer. Each
  scenario runs at most 30 s; all run at once, each with its own port and worker (a run takes about 15 s).
- The scenarios and the rules they judge (W11's token check runs on every call of every scenario, probe calls aside):

  | Scenario | What the referee does | Rules |
  | --- | --- | --- |
  | `register` | nothing to lease | W9 |
  | `ping`, `send`, `fail` | one turn of `Ping`, `Send` (3) or `Fail`; checks the one report the app makes | W4 |
  | `renew` | TTL 3 s, `Sleep` 5 s: renewals at most TTL / 2 apart, the end probe before the bound | W1, W2 |
  | `deadline` | renewals answered `503`, `Sleep` 10 s: no end probe or completion after the bound | W1 |
  | `bad-batch-type`, `-twice`, `-count`, `-ttl` | a batch with an unrequested type, two leases for one actor, one lease more than asked, a TTL of 0: no turn runs and the worker stops; releases are recorded, not required | W10 |
  | `start-up` | the create and send of `app.start` | W12 |
  | `renew-retry` | one renewal answered `503`: retried within `min(heartbeat / 4, 1 s)` + 0.5 s | W2 |
  | `renew-silent` | renewals never answered, `Sleep` 10 s: retried when cut off early, cut off by the worker, nothing after the bound | W1, W2, W7 |
  | `complete-retry` | a `Send` completion answered `503` once: retried with the same report (send ids included) within the budget | W4 |
  | `complete-silent` | completions never answered: cut off by the worker, no completion after the budget or the bound, no release | W4, W7 |
  | `lease-lost` | completion answered `leaseLost`: the turn is abandoned | W6 |
  | `rejected` | `Fail` answered `rejected` with a non-retryable `commit` failure: the next completions carry exactly it | W5 |
  | `rejected-retryable` | a `rejected` with a retryable failure: a protocol error, the turn is abandoned | W5, W6 |
  | `cancel` | a cancel request in a renewal's answer during `Sleep`: completes `cancelled`, no end probe | W2 |
  | `malformed-lease` | a `200` lease answer that does not decode: no turn runs, the worker stops | W6, W8 |
  | `unknown-variant` | a completion answer with an unknown `result`: the turn is abandoned | W6, W8 |
  | `redirect` | a `307` on `POST /leases`: the target stays unhit | W7 |
  | `unauthorized` | a `401` on `POST /leases`: no retry, the worker stops | W11 |
  | `contract-mismatch` | `contractMismatch` on `POST /leases`: the worker stops | W9 |
  | `stop-during-sleep` | `SIGTERM` 0.5 s into a `Sleep` of 1.5 s, 10 s until the kill: completes `returned` or nothing, never releases a turn whose handler returned | W3 |

- The library: `run(launcher, only) -> Result<Report, UnknownScenario>`, the `Launcher` trait (start, stop, ended; a
  dropped worker ends for good), `CommandLauncher`, `WorkerEnv`, `Report` (`exit_status`, `summary`), `scenario_names`.
- Proved by the crate's unit tests (a passing and a failing record per judge, the server, the report, the launcher with
  small shell commands) and `crates/cicada-conformance/tests/self_test.rs`
  (`the_rust_worker_passes_every_scenario`): the Rust `Worker` over `ActorClient`, with a client like `cicada
  worker`'s, through every scenario at once, every rule passing.

## 1. How-to: test a worker with the referee

**Where.** A new page `docs/how-to/test-a-worker.md` (title `Test a worker over HTTP`), linked from `docs/README.md`
and from `docs/guide/http.md`, `Run a worker over HTTP`.
**Text.** For a worker author in any language:
1. Implement the conformance app of `fixtures/worker.json` (`app`): the type `conformance.probe`, registered and leased
   with `app.hash`, its four messages as `app.messages` says (a `Sleep` POSTs to the probe URL it is given, without a
   token), and optionally the start-up steps of `app.start` (else W12 is not applicable).
2. Read `CICADA_SERVER`, `CICADA_TOKEN` (send `Authorization: Bearer <token>` on every call) and `CICADA_NODE_ID` (the
   owner id), as `cicada worker --server` does; end on `SIGTERM`.
3. Install the referee (`cargo install --git https://github.com/helico-tech/cicada.rs --tag v0.29.1
   cicada-conformance`) and run `cicada-conformance --command './my-worker'`; `--only <scenario>` repeats one.
4. Read the report: one entry per rule, the scenarios behind it and a detail with times from the scenario's start;
   the exit status suits any CI (0, 1, 2 as above).
Then the scenario table above, shortened to name and rules.
**Caveats.** Real time: run it on a machine that is not overloaded; the bounds have slack (0.5 s, TTL / 2 for
renewals) but a stalled machine can fail a timing rule. All scenarios run at once, so the command starts about 25
workers at the same time. The referee judges in the worker's favour and cannot see its clock or what start-up code
does with an error: W8 and W12 are partly judged, the rest of them stays with `fixtures/leases.json` and
`fixtures/status.json`. A worker's time limit per call must be at most about 10 s, or `renew-silent` and
`complete-silent` fail W7 (a call closed by the referee's stop or kill does not count as the worker's own cut). The
judges of "the worker stops" and "the turn is abandoned" assume the worker asks for leases at least every ~2.5 s while
it has nothing to run: a slower poller can pass "stops" wrongly and fail "abandoned" wrongly. A Rust worker cannot run it through the command line today: a Rust actor's contract is
derived from its types, and its hash is not `app.hash` (see Status).

## 2. The referee case per rule

**Where.** The table of worker rules written from the `worker-protocol-rules` handoff (its column `Referee case`).
**Text.** The scenarios of each rule from the table above: W1 `renew`, `deadline`, `renew-silent`; W2 `renew`,
`renew-retry`, `renew-silent`, `cancel`; W3 `stop-during-sleep`; W4 `ping`, `send`, `fail`, `complete-retry`,
`complete-silent`; W5 `rejected`, `rejected-retryable`; W6 `lease-lost`, `rejected-retryable`, `malformed-lease`,
`unknown-variant`; W7 `renew-silent`, `complete-silent`, `redirect`; W8 `malformed-lease`, `unknown-variant` (partly);
W9 `register`, `contract-mismatch`; W10 the four `bad-batch-*`; W11 every call of every scenario, and `unauthorized`;
W12 `start-up` (partly).
**Caveats.** The intro of that page loses "Nothing checks a worker against them yet".

## 3. The map of AGENTS.md

**Where.** `AGENTS.md`, `Map`, after the row of `crates/cicada-containers`.
**Text.** `| crates/cicada-conformance | The referee of a worker over HTTP (ADR 0089): the binary cicada-conformance;
server (the per-scenario server and its record), launcher (Launcher, CommandLauncher), scenario (running and the
shared readings), scenarios (normal and faults, each with its judge), report (format 1); tests/self_test.rs runs the
Rust worker through every scenario |`. In `Build and test`: `cargo test -p cicada-conformance --test self_test   #
the Rust worker over HTTP through every scenario of the referee, ~11 s`.
**Caveats.** None.

## Blocking

None.

## Status

Checks run on the branch: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace` with PostgreSQL (4058 passed, 0 failed, after fix round 1); `cargo test -p cicada-examples --test docs` (11 passed); `cargo deny check advisories` (ok); `openspec validate conformance-referee --strict` (valid). All text above is proposed; nothing protected was edited. Open for
the owner: the self-test puts a small `TurnSource` wrapper (`FixtureHash`) between the `Worker` and `ActorClient` that
registers and leases `conformance.probe` with the fixture's contract and hash, because the derived contract of a Rust
actor (its message schemas carry `$schema` and `title`) never equals `app.contract`. So `cicada worker --server` with a
Rust conformance app cannot pass `register` through the command line; the how-to should not promise it until a later
change settles it.
