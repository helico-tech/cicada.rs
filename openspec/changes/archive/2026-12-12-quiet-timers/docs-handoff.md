# Docs handoff for quiet-timers

Version: 0.36.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The ready-made actors' own timers and heartbeats leave no outcome when they end `done`. Five messages are now sent with
`Retention::REMOVE_ON_DONE`:

- the placement pool's `Check`, and each node's `Offer`, sent by `PlacementMember` (`cicada-actors`);
- the scheduler's `Tick`;
- the node-down monitor's `Poll`;
- the container actor's `Poll` (`cicada-containers`).

One that ends `failed` is listed as before. `cicada get outcomes` no longer shows the ones that end `done`; they were
76% of the outcomes of one Factory store. A hidden message answers "not found" to `cicada get message <id>` and
`cicada get caused <id>` (`Store::status` is `None`). Each hidden message does cause something, and for that the link
up ends; what was caused stays listed:

- a scheduled `Run` from its `Tick`;
- a pool's `Alert` (`silent`, `back`, `conflict`, `full`) and a grant's `Notify`, from a `Check` or an `Offer`;
- a container's progress, end and flow reply, from a `Poll`;
- a `NodeDown`, from the monitor's `Poll`.

Not hidden, because each comes once per thing that happens and is what an operator traces: the scheduler's `Run`, the
debouncer's and batcher's `Flush`, the heartbeat watch's `Expire`, a flow's `Continue`, and the pool's `Notify`,
`Alert` and `TellGone`.

A problem inside a turn that ends `done` is not shown by a failed record of the timer: a container runtime error or a
container's `failed` end inside a `Poll`, a node-down read problem (`lastProblem`), a `Check` that marks a node silent.
Each is reported by what it causes (the container's end, the alert), which stays listed.

No setting, message, field or contract changes: the retention is an option of the send, so no type's version rises.
A redriven or retried copy of a hidden timer keeps its retention. Timers armed before the upgrade keep their old
retention until they fire.

Proved by `a_tick_that_ends_done_is_not_listed_and_its_run_is` (`crates/cicada-actors/tests/scheduler.rs`),
`offers_and_checks_that_end_done_are_not_listed` (`crates/cicada-actors/tests/placement_member.rs`),
`a_poll_that_ends_done_is_not_listed` (`crates/cicada-actors/tests/node_down.rs`) and
`the_polls_that_end_done_are_not_listed_and_the_end_is` (`crates/cicada-containers/tests/actor.rs`). That a failed
one stays listed is the store's S10 rule, covered by the conformance suite.

## 1. Operations: what the outcomes do not show

**Where.** `docs/operations.md`, `On call`: next to "Start with `health`, `get nodes`, `get turns`, `get outcomes
--status failed` …".
**Text.** A note that the ready-made actors' own timers leave no outcome when they end `done`: the placement pool's
`Check` and `Offer`, the scheduler's `Tick`, the node-down monitor's `Poll` and the container actor's `Poll`. A failed
one is listed. `cicada get message` and `cicada get caused` answer not found for a hidden one, so the trace up from a
scheduled `Run`, a pool's `Alert` or grant `Notify`, a container's progress, end or flow reply, or a `NodeDown` stops
there; the caused message itself is listed. `Run`, `Flush`, `Expire` and a flow's `Continue` stay listed: they come
once per thing that happens, and are what you trace. A problem inside a timer's turn that ends `done` (a container
error inside a `Poll`, a node-down read problem) shows in what it causes or in the actor's state (`lastProblem`), not
as a failed timer.
**Caveats.** Timers armed before the upgrade keep their old retention until they fire. The store still keeps a
minimal record of each hidden message for its retention (the dedup window), which no command shows.

## 2. Actors guide: the scheduler, the placement pool and node-down alerts

**Where.** `docs/guide/actors.md`, `Scheduler`, `Placement pool` and `Node-down alerts`; or once in `Shared
conventions`.
**Text.** "The actor's own timer (`Tick`; `Check`, and each node's `Offer`; `Poll`) leaves no outcome when it ends
`done`; a failed one is listed. A `Run` the scheduler delivers, and an `Alert` or `Notify` of the pool, stay listed,
but `cicada get caused` cannot reach them from their timer." Link to the operations note.
**Caveats.** The retention of the message the scheduler delivers to its target is unchanged: a host's own poll sent by
a scheduler is still listed (out of scope, after `type-versions`).

## 3. Containers guide: the container actor's poll

**Where.** `docs/guide/containers.md`, `The container actor`, where it describes its polls and backoff.
**Text.** "The container actor's `Poll` leaves no outcome when it ends `done`, so a running container adds nothing to
the outcomes until it ends; its end is listed at the target. A runtime error inside a poll shows in the actor's state
and in the end it leads to, not as a failed `Poll`."
**Caveats.** None beyond those of item 1.

## Blocking

None.

## Status

Checks run on this branch, all passing: `cargo test -p cicada-actors --all-features` (983 passed),
`cargo test -p cicada-containers --all-features` (453 passed), the tests of the crates that use them (`cicada-agents`,
`cicada-otel`, `cicada-examples`, `cicada-sample-service`: 394 passed), `cargo clippy` of both crates with
`--all-features -D warnings`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`,
`cargo test -p cicada-examples --test docs` (11) and `--test skill` (18), `openspec validate quiet-timers --strict`.
All prose above is proposed text; none is written yet.
