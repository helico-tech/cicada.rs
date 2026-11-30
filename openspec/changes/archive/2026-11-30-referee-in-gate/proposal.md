# Proposal

## Why

The referee must stay honest: if our own Rust worker fails it, either the worker or the referee is wrong. Running the
Rust worker through it on every gate also tests the worker's behaviour from outside, over real HTTP (owner,
2026-11-30, deep dive on HTTP worker conformance).

## What Changes

- The conformance app written in Rust as an `App` worker (`cicada worker --server`), as a binary.
- A test that runs it against the referee by its command and fails on any rule that does not pass; the full gate runs
  it with `cargo test` (the design explains why no separate gate check).

To decide in the design: where the Rust conformance app lives (the referee's crate, `examples/` or
`sample-service/`); how the test runs it; its run time.

## Out of scope

- Running other languages' workers in our gate.
- A fault proxy in front of a real server.

## Order

After `referee-fault-scenarios`. Last in the line.

## Impact

Crates: cicada-conformance.

A second binary and a test in `cicada-conformance`; no change to the gate's scripts.
