# F07 — A failed run can be retried

Source: developer-experience review, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A failed run is final: it ignores `Continue`, `Reply` and `Cancel`, and "a new job needs a new run key"
(`crates/cicada-actors/src/flow.rs:631-633`). A step that failed because of a bug in the flow's own code cannot be
tried again after the fix. The developer starts over under a new key and repeats every step that had already worked.

## Change

A way to run a failed run again: `run.retry().await?` on the handle of F01, and a message of the flow actor behind
it.

The design must settle what "again" means, because a run that fails in its main phase runs its cleanup before it
ends (`fail`, `flow.rs:3738-3760`, calls `cancel`, which arms `Flow::on_cancel`):

- **Resume**: keep the journal, clear the failure, run the failed step again. Right when the cleanup undid nothing.
  Wrong when it did: the earlier steps are in the journal as done, and their effects are gone.
- **Restart**: run from the first step with the same input. The steps' idempotency keys must then differ from the
  first attempt's, or the services will answer with the results of work that was undone.
- A flow could choose: stay failed without cleanup until someone retries or cancels it.

Pick the one that serves the case above with the least to learn, and say in the docs when it is the wrong tool.

Found by F01: `FlowHandle::result` right after `retry()` can still read the old `failed` state, as the message is only
queued. A caller must not get the old failure for a run that was just retried.

Found by D01: a run that ends `failed` commits a turn that went well (`fn fail` in `crates/cicada-actors/src/flow.rs`), so
the turn log, which D01 turns on by default, says nothing. Log one warning there with the run, the step and the reason:
the developer who broke a flow looks at the terminal first. D01's sentence on this in the guide changes with it.

## Done when

- [ ] A test on virtual time: a flow of three steps fails in the third; after a retry the third runs again and the
      run ends done; the first two were called as often as the design says.
- [ ] A test: retrying a run that is running, done or cancelled is refused with a clear answer and changes nothing.
- [ ] A test: a parent that awaited the run with `request_flow` got its failure once; the design says what it gets
      after a retry, and the test shows it.
- [ ] The contract snapshots are updated. `docs/guide/actors.md` says how to retry a run and when not to.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Editing a run's journal by hand. The route and the command for it: F02.
