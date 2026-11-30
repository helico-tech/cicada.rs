# Proposal

## Why

Most of a worker's duties show only when something goes wrong: a lost answer, a 503, a lease lost while completing,
a rejected report, a redirect. The referee of `conformance-referee` judges only the normal scenarios (owner,
2026-11-30, deep dive on HTTP worker conformance).

## What Changes

- Fault scenarios in the referee: a renewal answered with 503 or not at all; a completion answered with 503 and then
  accepted (the retried body must be the same); a completion that times out and then gets `LeaseLost`; `Rejected`; a
  cancel request in a renewal's answer; a malformed 200; a 307 redirect; a 401; a contract mismatch. The design lists
  them; the classification of actor API answers (W12) stays with `fixtures/status.json`, as the referee cannot see
  what start-up code does with an error.
- Rules judged here: W3, W4, W5, W6, W7, W8 and W12.

To decide in the design: how a scenario injects each fault; how the referee tells a lost answer from a slow one in
its record; which scenarios share one run.

## Grouped

Grouped with `conformance-referee` (ADR 0083): one design and tasks in that change's folder, one builder; archived
together.

## Out of scope

- A fault proxy in front of a real server (a later change, if wanted).
- New rules beyond W1-W12.

## Order

After `conformance-referee`. Before `referee-in-gate`.

## Impact

Crates: cicada-conformance.

The referee's scenarios and their tests; the docs handoff's how-to gains the fault scenarios.
