# C03 — A container job ends when its polls run out

Source: the builder of C01, 2026-12-24.

## Problem

A poll of the container actor is a message with 7 attempts (`retry_policy` in
`crates/cicada-containers/src/actor/mod.rs`). When a turn is cut off at its time limit seven times in a row, the message
fails for good, nothing arms the next poll, and the job hangs: it never sends its end, and a flow that waits for it waits
for ever. Before C01 this happened with every pull longer than the node's turn limit. Since C01 a container turn has an
hour (`ContainerJob::MAX_TURN`), so it needs a pull of more than an hour, or a runtime that hangs in another call.

## Change

A poll whose attempts are used up ends the job instead of leaving it: `failed`, with the kind `runtimeErrors` and a
reason that names the step and the time limit, sent like any other end. The errors a turn can catch itself are counted
in the state already; this is about a turn that is cut off, so the last attempt has to know that it is the last
(`turn.message().failures`, as `collect` uses it with `COLLECT_TRIES`).

An end like this keeps its container and its networks until `Remove`, by the rule of C01.

Look for the same hole in the other phases: a cut-off inspect, stop, collect or remove.

With it, three texts that the last review of C01 named:

- Without a store, a job that declares `outputs` loses its folder at the end, as only the log's tail is kept. The section
  "Removal at the end" of `docs/guide/containers.md`, the doc of `remove_on_end` and the changelog say that the outputs
  are safe. Say it there in one sentence, and look whether a job that declares outputs without a store should warn once.
- `docs/guide/containers.md`, "Without a store nothing changes", reads oddly now that the container goes right after.
- The contract's description of `pending` (`RawState`) does not say that `pending.outputs.error` holds a marker while an
  unread log is collected; `ContainerState::pending` does.

## Done when

- [ ] A test on virtual time: a `create` that never returns ends the job `failed` with that reason, once, after the last
      attempt; nothing hangs.
- [ ] A test for each other phase that had the hole, or a line in the brief that says why it has none.
- [ ] A pull that is cut off once and then succeeds goes on as now.
- [ ] `docs/guide/containers.md` says what happens when a pull takes longer than the limit.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-examples --test docs
```

## Out of scope

A pull that goes on across turns.
