# Test a worker over HTTP

The referee `cicada-conformance` (from 0.29.1) runs a worker over HTTP, in any language, through a set of scenarios
and judges each of the [rules for a worker](../worker-rules.md) W1–W12. It plays the server: the worker leases turns
from it, and it records every call and checks the record.

## Prepare the worker

1. Implement the conformance app that `app` in [fixtures/worker.json](../../fixtures/worker.json) describes: the type
   `conformance.probe`, registered and leased with `app.hash`, and its four messages as `app.messages` says. A
   `Sleep` POSTs to the probe URL it is given, without a token. The start-up steps of `app.start` are optional;
   without them W12 is not applicable.
2. Read `CICADA_SERVER` (the server's URL), `CICADA_TOKEN` (send `Authorization: Bearer <token>` on every call) and
   `CICADA_NODE_ID` (the owner id), as `cicada worker --server` does, and end on `SIGTERM`.

## Run the referee

```sh
cargo install --git https://github.com/helico-tech/cicada.rs --tag v0.29.1 cicada-conformance
cicada-conformance --command './my-worker' --report report.json
```

The referee runs the command once per scenario under `sh -c`, in a process group of its own, with the three variables
set for that scenario. The worker's output goes to the referee's stderr. At a scenario's end the group gets `SIGTERM`,
and `SIGKILL` 5 s later unless every process of the group is gone by then. All scenarios run at once, each with its
own port and worker, so the command starts about 25 workers at the same time; a run takes about 15 s.
`--only <scenario>` repeats one scenario. On `SIGINT` or `SIGTERM` the referee kills every worker's group and exits
with 130 or 143, without a report.

## Read the report

The report goes to stdout, or to the `--report` file, and one line per rule goes to stderr. It is JSON, format 1:

```json
{"format": 1, "referee": "0.29.1", "rules": [
  {"id": "W1", "verdict": "pass", "partly": false,
   "scenarios": [{"name": "renew", "verdict": "pass", "detail": "…"}]}
]}
```

Every rule W1–W12 has an entry, in order, with the scenarios behind it and a detail with times from the scenario's
start. A rule with a failing scenario fails; one that no scenario judged is `not-applicable`. `partly` is true for W8
and W12. The exit status suits any CI: 0 when no rule fails, 1 when one fails, 2 for a usage error, an unknown
`--only` name, or a worker that never called.

## The scenarios

W11's token check runs on every call of every scenario, the probe calls aside.

| Scenario | What the referee does | Rules |
| --- | --- | --- |
| `register` | Nothing to lease | W9 |
| `ping`, `send`, `fail` | One turn of `Ping`, `Send` (3) or `Fail`; checks its one report | W4 |
| `renew` | TTL 3 s and a `Sleep` of 5 s: renewals at most TTL / 2 apart, the end probe before the lease's bound | W1, W2 |
| `deadline` | Renewals answered `503` and a `Sleep` of 10 s: no end probe or completion after the bound | W1 |
| `bad-batch-type`, `-twice`, `-count`, `-ttl` | A batch with an unrequested type, two leases for one actor, one lease more than asked, or a TTL of 0: no turn runs and the worker stops | W10 |
| `start-up` | The create and send of `app.start` | W12 |
| `renew-retry` | One renewal answered `503`: retried within `min(heartbeat / 4, 1 s)` + 0.5 s | W2 |
| `renew-silent` | Renewals never answered and a `Sleep` of 10 s: retried, cut off by the worker, nothing after the bound | W1, W2, W7 |
| `complete-retry` | A `Send` completion answered `503` once: retried with the same report, send ids included | W4 |
| `complete-silent` | Completions never answered: cut off by the worker, nothing after the budget or the bound, no release | W4, W7 |
| `lease-lost` | A completion answered `leaseLost`: the turn is abandoned | W6 |
| `rejected` | `Fail` answered `rejected` with a non-retryable `commit` failure: the next completions carry exactly it | W5 |
| `rejected-retryable` | A `rejected` with a retryable failure: a protocol error, the turn is abandoned | W5, W6 |
| `cancel` | A cancel request in a renewal's answer during `Sleep`: completes `cancelled`, no end probe | W2 |
| `malformed-lease` | A `200` lease answer that does not decode: no turn runs, the worker stops | W6, W8 |
| `unknown-variant` | A completion answer with an unknown `result`: the turn is abandoned | W6, W8 |
| `redirect` | A `307` on `POST /leases`: the target stays unhit | W7 |
| `unauthorized` | A `401` on `POST /leases`: no retry, the worker stops | W11 |
| `contract-mismatch` | `contractMismatch` on `POST /leases`: the worker stops | W9 |
| `stop-during-sleep` | `SIGTERM` 0.5 s into a `Sleep` of 1.5 s: completes `returned` or nothing, never releases a turn whose handler returned | W3 |

## Timing and limits

The referee runs on real time and judges in the worker's favour. The bound of a lease is the time the referee sent the
granting or renewing answer plus the TTL, which is later than the worker's own deadline by its margin. TTLs are 2 s,
and 3 s in `renew`. Each scenario runs at most 30 s.

- **A quiet machine.** The bounds have slack (0.5 s, and TTL / 2 for renewals), but a stalled machine can fail a
  timing rule.
- **Call time limits.** A worker's time limit per call must be at most about 10 s, or `renew-silent` and
  `complete-silent` fail W7. A call closed by the referee's stop or kill does not count as the worker's own cut.
- **Poll often.** "The worker stops" means no lease request within 3 s of the answer, or the process ended. "The turn
  is abandoned" means no release and no further completion of that lease, while a lease request comes more than 0.5 s
  after the answer. Both assume the worker asks for leases at least every ~2.5 s while it has nothing to run: a slower
  poller can pass "stops" wrongly and fail "abandoned" wrongly.
- **What it cannot see.** The worker's clock, and what start-up code does with an error: W8 and W12 are partly judged.
- **A Rust worker.** A Rust actor's contract is derived from its types, and its hash is not `app.hash`, so a Rust
  conformance app does not pass `register` through the command line yet. The referee's own self-test runs the Rust
  worker with the fixture's contract and hash.

The referee is also a library (`crates/cicada-conformance`): `run(launcher, only)` with the `Launcher` trait or the
ready `CommandLauncher`, and the `Report` it returns.
