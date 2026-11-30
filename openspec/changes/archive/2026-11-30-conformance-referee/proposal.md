# Proposal

## Why

The worker rules (`worker-protocol-rules`) need a test that a worker in any language can run. A worker's behaviour
over time can only be judged from outside: by a server that plays the protocol, records every call with its time and
checks the record against the rules (owner, 2026-11-30, deep dive on HTTP worker conformance).

## What Changes

- A new workspace crate with a binary, the referee: it serves the lease routes, type registration and the actor API
  routes on the real wire format (`cicada::api`), hands out leases for the conformance app's types, records each call,
  and judges the normal scenarios: a plain turn, a short TTL that needs renewals, and a batch the worker must refuse.
- Rules judged here: W1 (the slow actor reports to the referee, and no report may come after the deadline), W2, W9,
  W10 and W11.
- A JSON report with pass, fail or not applicable per rule, and an exit status, so any CI can run it. Installed with
  `cargo install --git ... --tag vX.Y.Z` (owner's pick: no Docker image, no new release asset).

To decide in the design: the crate name and how the worker under test is started (the referee runs a command, or the
author starts the worker against the referee's URL); the scenario format; time limits per scenario; the report's
schema.

## Out of scope

- Fault scenarios (`referee-fault-scenarios`).
- Running our own worker through it in the gate (`referee-in-gate`).
- A real server with a database behind the referee.

## Order

After `worker-protocol-rules`. Before `referee-fault-scenarios`.

## Impact

Crates: cicada-conformance (new).

A new crate in the workspace, its tests on virtual or short real time; docs handoff for a how-to on running it.
