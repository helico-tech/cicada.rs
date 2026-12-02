# Docs handoff for flow-step-replaying

Version: 0.29.4. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-actors` gets `Step::replaying() -> bool`: true while the journal holds saved entries ahead of this point of the
flow, or once a helper of this execution suspended it (a new entry, a sleep not over, a parked wait, a wait's decision,
a failed step or a misuse). Code under `if !step.replaying() { … }` runs once per point of a run, in the turn that
first reaches it, at least once. Over a `Cleanup` it reads the cleanup journal. Nothing else changes: existing flows
behave as before.

Proved by `replaying_holds_ahead_of_saved_entries_and_after_a_suspension_in_the_same_execution` in
`crates/cicada-actors/src/flow.rs`, `a_mark_under_not_replaying_is_noted_once_per_point_and_again_by_a_retried_turn`
in `crates/cicada-actors/tests/flow.rs` (marks before the first step, between a step and a sleep, after a wait and at
the end are noted once over a run with a deliver-now during the sleep and a public `Continue` while parked; the mark
before a step that fails once is noted twice), and the doctest of `Step::replaying`.

## 1. A log line once per run

**Where.** `docs/guide/actors.md`, the flow section, after the paragraph that ends "Put service calls, clocks and
randomness inside steps." (about line 1071).
**Text.** Add the exception to the bold rule, for example: "**Code outside steps must be deterministic and free of
external effects**, except a log line under `!step.replaying()`." Then a short paragraph and block:

> `run` replays from the top, so a `tracing::info!` between steps repeats on every turn. From 0.29.4,
> `step.replaying()` tells a replay from the first time this point is reached: it is true while saved entries are
> ahead, or once a helper of this execution has suspended it. Guard a log line with it to write it once per run:

```rust
if !step.replaying() {
    tracing::info!(%repo, "run started");
}
let commit: String = step.run("fetch", |_key| async { Ok("abc123".to_owned()) }).await?;
if !step.replaying() {
    tracing::info!(%commit, "repo fetched");
}
```

It is compiled from the doctest of `Step::replaying` in `crates/cicada-actors/src/flow.rs`; as a guide block it needs
the `Flow` impl around it as hidden lines, as in that doctest.

**Caveats.** At least once, not exactly once: a turn that fails before its commit (a step closure's retryable error, a
crash) writes the line again in its retry. Never put an effect that must not repeat under it: use `step.run`. Never
use it for control flow: calling a `Step` helper only under `!replaying()`, or branching on it, makes the next replay
miss the journal, and the run fails for good. In `on_cancel` it reads the cleanup journal.

## Blocking

None.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed), `--doc` (59 passed) and `--test skill` (18 passed). The
text above is proposed; no protected prose is written yet.
