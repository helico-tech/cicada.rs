# T12 — The TypeScript worker runs turns side by side and finishes them at a stop

Source: the builder of T04, 2026-12-24.

## Problem

The worker of T04 (`typescript/src/worker/worker.ts`) runs one turn at a time, and a stop interrupts the handler that is
running at once. The Rust worker (`crates/cicada/src/runtime/worker.rs`, `WorkerConfig`) runs 16 turns side by side and
gives them 30 seconds to end at a stop.

In TypeScript most handlers wait for the network: a flow's step that calls a model for a minute keeps every other actor
of the worker waiting. The way out in the doc, more workers in one process with the same owner, is work for the user.
And each deploy interrupts the turn that is running, so its calls happen again.

## Change

- An option for how many turns run at once, 16 by default as in Rust. The worker asks for as many as it has places for;
  each turn has its own signal, renewal and report. One actor never has two turns at once: the server sees to that.
- `run(signal)`: when the signal aborts, the worker takes no new turns and gives the running ones a time to end, 30
  seconds by default as in Rust. What has not ended then is interrupted and released, as a stop does today.
- An error in one turn does not touch the others, and a refused completion ends only its own turn.
- The names of the options follow those of the Rust worker where they mean the same.

## Done when

- [ ] Tests on a fake source: 16 slow turns run side by side and a 17th waits; a stop lets a handler end within its time
      and reports it, and interrupts and releases one that takes longer; a lost lease of one turn leaves the others alone.
- [ ] The referee passes W1 to W12 with the default options.
- [ ] `docs/guide/typescript.md` says how many turns run at once and what a stop does.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Worker threads: a handler that computes for long still blocks the process, and the guide says so.
