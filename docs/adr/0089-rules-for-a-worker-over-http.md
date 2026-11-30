# 0089. Rules for a worker over HTTP

Date: 2026-11-30

## Status

Proposed for `worker-protocol-rules`. Collects duties decided in [ADR 0037](0037-leasing-turns-outside-the-node.md),
[ADR 0038](0038-completing-leased-turns.md), [ADR 0040](0040-remote-turns-over-http.md),
[ADR 0047](0047-canonical-json-and-conformance-fixtures.md), [ADR 0087](0087-scoped-bearer-tokens-for-serve.md) and
[ADR 0088](0088-start-hooks-in-workers-over-http.md) as numbered rules, and adds the conformance app. No guarantee,
wire format or behaviour of the Rust worker changes.

## Context

A worker over HTTP may be written in any language. The server's fencing keeps G1–G5 for the store whatever a worker
does, but some duties only the worker can keep: stopping a handler at its deadline, renewing in time, completing with
one report, never releasing a turn whose handler returned. They are spread over the ADRs above and the architecture's
section on workers, and the Rust worker's tests check them only inside the crates. `fixtures/` (ADR 0047) checks the
bytes a worker sends, not what it does over time.

## Decision

A worker over HTTP conforms when it keeps these rules; `cicada worker --server` (an `App` worker, whose HTTP client
follows no redirects and bounds every call) is the reference. The *deadline* of a lease is the worker's monotonic time
when it sent the request that granted or renewed it, plus the granted TTL, less `min(TTL / 10, 1 s)`; a renewal keeps
the later of the old deadline and the new one.

- **W1 Deadline.** When the deadline passes the worker cancels the handler, by force or by a cancel signal, and starts
  no completion after it. A handler must yield to that signal; one that does not (a blocking call) keeps running past
  its lease, and the worker warns. Such a handler does not conform for turns that may outlast a lease.
- **W2 Renewal.** While a turn runs the worker renews every `max(TTL / 3, 1 ns)` of the latest confirmed TTL, at once
  when less than that is left. A failed renewal of any kind (unavailable, invalid, fatal, malformed) is retried after
  `min(heartbeat / 4, 1 s)` until the deadline or a lost lease. A cancel request in a renewal's answer cancels the
  handler, and the turn completes `Cancelled`; a handler that already returned keeps its report.
- **W3 Release.** The worker releases only a turn whose handler never started (a late grant, a type it does not host),
  one whose handler it stopped without the handler returning (the worker stopping), and a bad batch (W10). After an
  operator's cancel request it completes `Cancelled` instead. It never releases a turn whose handler returned or
  failed: that turn completes or is left to expire (G6).
- **W4 One report.** A turn has one report, fixed when the handler ends, send ids included. A completion answered
  `Unavailable` is retried with the same report, within a budget of the completion's start plus the latest confirmed
  TTL and before the deadline. The handler never runs again for the same lease.
- **W5 Rejected.** `Rejected` replaces the report with the failure it carries, for good; only that failure is sent
  after it. A rejection of a non-retryable failure, or one that carries a retryable or invalid failure, is a protocol
  error (W6).
- **W6 Abandon.** On a completion answered `LeaseLost`, `Invalid` or `Fatal`, a malformed success, a protocol error or
  a spent budget, the worker stops the turn without releasing it or completing again; the lease expires. A lease
  request answered `ContractMismatch`, `Invalid` or `Fatal`, or with a malformed success, stops the worker.
- **W7 Transport.** Answers are classified by their real HTTP status as `fixtures/status.json` says, never by
  `Problem.status`. Redirects are not followed and the HTTP client retries no request by itself. Each call has a time
  limit; a call cut off by it is uncertain, like `Unavailable`.
- **W8 Decoding.** Answers decode as `fixtures/leases.json` says: unknown result variants and invalid policies are
  errors, unknown envelope fields are ignored, integers keep the full i64 range, and instants and ISO durations keep
  nanoseconds.
- **W9 Identity.** The owner id is stable, at most 200 characters and without NUL. Each type is registered or found
  with the contract hash of `fixtures/canonical.json` and `fixtures/contracts.json`, and leased with that hash;
  `ContractMismatch` stops the worker instead of retrying.
- **W10 Batch check.** A lease answer holds at most the requested number of leases, only requested types, one lease
  per actor, messages to their lease's actor and a TTL of at least 2 ns; otherwise the worker releases every lease in
  it, best effort, and stops as on `Fatal`.
- **W11 Token.** With a token configured, every call sends `Authorization: Bearer <token>`. A `401` or `403` is
  `Fatal`: on a lease request it stops the worker, on a completion it abandons the turn (W6), and a renewal retries it
  until the deadline (W2).
- **W12 Actor API.** A worker that gives start-up code the actor API over HTTP (create, send, watch) classifies its
  answers as the `actorApi` member of `fixtures/status.json` says.

`fixtures/worker.json`, format 1, lists the rules by id and holds the *conformance app*: one actor type,
`conformance.probe`, with its contract, its hash and what each message does, plus the start-up steps for W12. A worker
author implements it in their language to run the referee against their worker.

## Consequences

- Worker authors have one list to build against, and the referee (`conformance-referee`) one list to judge.
- A new duty of a worker needs a new rule here, in `fixtures/worker.json` and in the referee.
- The fixtures archive gains a fifth file.
