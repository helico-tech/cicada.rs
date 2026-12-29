# R01 — Read the facts of an agent run in one place

## Problem

Stop and transcript both search the journal for `START`. Files and transcript both build the container name. A run can have a key while waiting for placement, and a start request can end without the agent running.

## Change

Move the interpretation of the run's state and the naming of its container to the run module. Leave stop, file and transcript decisions with their readers (ADR 0149).

## Design

A private `RunFacts` in `crates/cicada-agents/src/run/facts.rs` borrows the existing state. Read setup, request, status and output facts independently, only as needed. Derive the actor address and runtime name there. Do not copy the journal, fetch actors, infer execution from a request or introduce a second lifecycle. Preserve each caller's error handling and the transcript's cached identity if the run disappears.

## Done when

- [ ] Inspect `route.rs` and `transcript.rs`: neither searches journal entries, decodes setup or run output fields, nor constructs container addresses or names.
- [ ] Test facts before setup, with a key before a request, after a request with `notStarted`, and with a final sequence. Unneeded invalid setup must not break an ended run's stop.
- [ ] Route and transcript tests retain early stop (409), cancelling or ended stop (204), files below `/out`, and detection of missing events. Keep the tests through the public interface.

## Check

```sh
cargo test -p cicada-agents
node --test typescript/test/agent-run.test.ts
```

## Out of scope

Changes to journal entries, state, guarantees, public interfaces, TypeScript, or the wire. Runtime eligibility is R03.
