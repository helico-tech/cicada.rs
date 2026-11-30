# Proposal

## Why

A worker over HTTP can be written in any language, but only the bytes it sends can be checked today (`fixtures/`,
ADR 0047). Its duties over time (stop the handler by the deadline, renew on time, retry a completion with the same
report, never release a turn whose handler ended) are spread over ADRs 0037, 0038, 0040, 0087 and 0088 and the
architecture's section on workers, and are tested only inside the Rust crates. A worker author has no single list to
build against, and no test to prove it (owner, 2026-11-30, deep dive on HTTP worker conformance).

## What Changes

- An ADR with the numbered rules a worker over HTTP must keep, each with its source and what breaks without it:
  W1 stop the handler by the deadline (request time + TTL - min(TTL/10, 1 s)), by force or by a cancel signal the
  handler obeys (owner's pick: strict); W2 renew every TTL/3 and keep the later deadline; W3 never release a turn
  whose handler ended; W4 retry an `Unavailable` completion with the same report within its budget, never the
  handler; W5 replace the report on `Rejected`; W6 abandon without release on `LeaseLost`, `Invalid`, `Fatal`, a
  malformed success or a spent budget; W7 classify by the real HTTP status, follow no redirects, no automatic retry of
  a mutation; W8 strict decoding; W9 canonical JSON and contract hashes; W10 check each batch and release a bad one;
  W11 send a `worker` token; W12 classify the actor API answers of `fixtures/status.json`.
- The conformance app: a few test actor types (for example echo, slow, fail n times, send) whose contracts are
  published in `fixtures/`, for a worker author to implement in their language and run against the referee
  (`conformance-referee`).
- The docs session gets a table of the rules for the docs, in the style of `docs/guarantees.md`, through the handoff.

To decide in the design: the exact rule texts and their numbering; the conformance app's types and messages; the
fixture file name and its place in the fixtures archive (`scripts/package-fixtures.py` checks exact membership).

## Out of scope

- The referee itself (`conformance-referee`, `referee-fault-scenarios`).
- Changing any worker behaviour or wire format: the rules describe what the Rust worker already does.
- Rules for a server or store implementation in another language.

## Order

After `openapi-token-security`. Before `conformance-referee`.

## Impact

Crates: cicada.

A new ADR and its row in `docs/adr/README.md`; a new fixture file checked by `crates/cicada/tests/fixtures.rs` and
packed by `scripts/package-fixtures.py` and the release driver `scripts/gate.py`; docs handoff for the rules table.
