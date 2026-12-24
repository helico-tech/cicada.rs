# F03 — A step's error can be caught

Source: developer-experience review, 2026-12-24. This task needs a design first, and an ADR: it changes the journal.

## Problem

When a step's closure returns `Err`, `Step::run` stores it (`Latch::Failed`,
`crates/cicada-actors/src/flow.rs:1932-1933`) and returns `Suspend` to the flow's code, not the error (`:1939`).
Once that is set, every later step returns `Suspend` at once (`:1914-1916`), and it "wins over what the flow
returns" (`:1653-1655`). The doc says it: "catching the error changes nothing" (`:1872-1873`). `settle` (`:3521`)
then calls `fail` (`:3738`): the turn is tried again while the policy allows, and after that the run fails and its
cleanup runs.

So this code compiles and silently does nothing:

```rust
match step.run("charge", |key| charge(key)).await {
    Ok(receipt) => …,
    Err(_) => step.run("notify-declined", |key| notify(key)).await?,   // never runs
}
```

The doc's way out is to return the business error as a successful value (`:1878-1879`), which every flow author has
to find out first.

## Change

After the retries of a step are used up, or at once for a permanent error, `step.run` returns the error to the
flow's code. The failed step is written to the journal with its error, so a replay returns the same error without
calling the closure again. A flow that passes the error on with `?` fails as it does today. A flow that handles it
goes on.

The design decides: the type the flow sees (it must say whether the error was permanent, and carry the text); how a
failed step is stored in `JournalEntry::Step` so that journals written by 0.40 still decode; what the retry counter
is when a step has no policy of its own (F06 adds one); and what `Cleanup` sees of a caught failure.

The journal is part of every flow's contract, so the contract hash of every flow changes. Read ADR 0100 for how a
changed contract replaces the stored one, and say in the changelog what a user must do. Regenerate the contract
snapshots (`CICADA_UPDATE_CONTRACTS=true`) and add a state sample of a journal with a failed step next to the six in
`sample-service/tests/states/flow-onboarding/`.

Write one ADR, "Flows: caught errors, signals, parallel steps, step retry and run retry", with this task's part.
F04 to F07 each add their part to it.

## Done when

- [ ] A test on virtual time: the flow above runs `notify-declined` after `charge` has failed its last attempt, and
      the run ends done.
- [ ] A test: the node restarts between the failure and the next step; the replay does not call `charge` again and
      takes the same branch.
- [ ] A test: a flow that returns the error with `?` fails with the same reason as today and runs its cleanup.
- [ ] A test: a journal written by 0.40.2 (a state sample) still decodes and replays.
- [ ] The flow section of `docs/guide/actors.md` shows a caught error, and no longer says that catching changes
      nothing.

## Check

```sh
cargo test -p cicada-actors --all-features flow
CICADA_UPDATE_CONTRACTS=true cargo test --workspace && git status --short
cargo test -p cicada-examples --doc --test docs
```

## Out of scope

A retry policy per step: F06. Retrying a failed run: F07.
