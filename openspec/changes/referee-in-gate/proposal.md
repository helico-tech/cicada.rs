# Proposal

## Why

The referee must stay honest: if our own Rust worker fails it, either the worker or the referee is wrong. Running the
Rust worker through it on every gate also tests the worker's behaviour from outside, over real HTTP (owner,
2026-11-30, deep dive on HTTP worker conformance).

## What Changes

- The conformance app written in Rust as an `App` worker (`cicada worker --server`).
- A gate check that runs it against the referee and fails on any rule that does not pass.

To decide in the design: where the Rust conformance app lives (the referee's crate, `examples/` or
`sample-service/`); the gate check's name and class in `scripts/gate-policy.json`; its run time.

## Out of scope

- Running other languages' workers in our gate.
- A fault proxy in front of a real server.

## Order

After `referee-fault-scenarios`. Last in the line.

## Impact

Crates: cicada-conformance.

`scripts/gate-policy.json` and a check in `scripts/ci/`; the gate's script tests if the policy's shape changes.
