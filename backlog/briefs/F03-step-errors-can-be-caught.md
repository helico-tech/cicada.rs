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

- [x] A test on virtual time: the flow above runs `notify-declined` after `charge` has failed its last attempt, and
      the run ends done.
- [x] A test: the node restarts between the failure and the next step; the replay does not call `charge` again and
      takes the same branch.
- [x] A test: a flow that returns the error with `?` fails with the same reason as today and runs its cleanup.
- [x] A test: a journal written by 0.40.2 (a state sample) still decodes and replays.
- [x] The flow section of `docs/guide/actors.md` shows a caught error, and no longer says that catching changes
      nothing.

## Check

```sh
cargo test -p cicada-actors --all-features flow
CICADA_UPDATE_CONTRACTS=true cargo test --workspace && git status --short
cargo test -p cicada-examples --doc --test docs
```

## Out of scope

A retry policy per step: F06. Retrying a failed run: F07.

## Design

**What a user writes.** The signature of `step.run` stays `Result<T, HandlerError>`; only what `Err` means changes.

```rust
match step.run("charge", |key| charge(order, key)).await {
    Ok(receipt) => ship(step, receipt).await?,
    Err(e) if e.is_permanent() => step.run("notify-declined", |key| notify(key, e.to_string())).await?,
    Err(e) => return Err(e),                      // out of attempts: the run fails, as with `?`
}
```

An `Err` is always the final error of that step: permanent, or its last attempt. `HandlerError` has what the flow
needs already: `is_permanent()` is the closure's own, `to_string()` is the text of the last attempt. The original
error value is gone: only the text is saved. Data to branch on, such as a decline code, stays a successful value.

**A step in progress never returns to the flow.** Today a new step, sleep or open wait returns an `Err` that means
"suspended". With `match` around a step that branch would run after every *successful* first execution, with a false
error: it would log, compute on a default, or panic and fail the turn. So a helper that suspends stays pending, and
the runner drops the flow's future as soon as a helper has decided the turn. The same holds for misuse (a repeated id,
a changed flow). `?` on `sleep`, `send`, `request` and `wait` stays as it is; those never give the flow an error.

**What happens, turn by turn.**

1. The closure fails with an attempt left: the turn fails and is tried again, as today. Nothing is saved.
2. It fails for good: the turn succeeds, saves the failed step and arms the next `Continue`.
3. That turn replays the failed step: `step.run` returns the saved error, without calling the closure.
4. The flow handles it and goes on, or returns it: then this turn ends the main code at once, whatever the flow's
   retry policy, with the same `failure` text as today, and the cleanup runs.

A failing run thus takes one turn and one journal entry more than today. The runner knows a passed-on step error by a
private error type inside the `HandlerError`, also when it is the `source` of an error of the flow's own. An error made
from its text alone, `HandlerError::msg(format!("charge: {e}"))`, is an ordinary error of the flow code and is retried by the policy, as today; `HandlerError::permanent(…)` ends at once.
Panics and turns over their maximum duration are no errors of the step: they fail the turn as today.

**The retry counter.** Without a policy of its own a step uses `Flow::retry()`, counted on the armed `Continue`
(`failures + 1`), as today. Each saved entry arms a new `Continue`, so every step starts from zero; a public `Continue`
resets the count. F06 adds a policy per step in the same place.

**On the wire.** A new variant next to `Step`, not new fields on it, so that a reader of `result` never takes a
failure for a `null`:

```json
{"kind": "stepFailed", "id": "charge", "error": "card declined", "permanent": true, "at": "2026-12-24T10:00:00Z"}
```

Rust: `JournalEntry::StepFailed { id, error, permanent, at }`. `error` is cleaned of NUL and cut at 1000 characters,
like `failure`. Its `kind()` is `step`, so replay matches it to `step.run`. Every journal since 0.17 decodes
unchanged. `FLOW_VERSION` becomes 3; F04 to F07 share it when they land before 0.41.0 is released.

**What a cleanup sees.** `main_result(id)` is `None` for a failed step, as today, when it leaves no entry: a missing
result does not prove that nothing happened. `main_journal()` holds the entry. `failure()` is only the error that ended
the run, never a caught one. The steps of a cleanup follow the same rules: a cleanup may catch its own step's error.
`FlowState::result(id)` is `None` for a failed step too.

**The docs warn once.** A failed step may still have acted: a charge that timed out may have gone through.

**What breaks for users.**

- A flow that ignored a step's error (`let _ =`, `.ok()`, `unwrap_or`) failed before; now it goes on. Look for these.
- The contract of every flow changes. New nodes replace the registration by themselves (ADR 0100), and older nodes
  claim no more turns of flows. Record contract snapshots again with `CICADA_UPDATE_CONTRACTS=true`.
- An exhaustive `match` on `JournalEntry` needs an arm for `StepFailed`. A host that shows progress sees the entry.
- Code after a caught suspension no longer runs. It could not do anything useful before.

**Tests that change with it.** Three in `crates/cicada-actors/tests/flow.rs` that swallow an error or a suspension
(`a_swallowed_step_failure_…`, `a_swallowed_suspension_then_a_hang_or_panic_…`, `the_last_attempt_of_a_failing_step_…`),
and those that count the turns or entries of a failed run. The unit tests in `flow.rs` keep their assertions; their
`block_on` becomes a helper that reads "pending" as suspended. The 0.40.2 sample is recorded before any code changes.

**ADR** 0113, "Flows: caught errors, signals, parallel steps, step retry and run retry" (0110 is A07's). It changes
ADR 0080: a step's last failure no longer ends the main code by itself.

**Not taken.**

- `Result<T, StepError>`: typed, but every `step.run(…).await` at the end of a flow would no longer compile, to gain
  only the step's id.
- `error` and `permanent` on `JournalEntry::Step`: allows an entry with a result and an error, and shows old readers
  of `result` a `null`.
- Keep returning the suspension as an `Err` with a test such as `e.is_suspended()`: every `match` would have to know.
- Give the error to the flow in the turn that failed, without saving it first: a crash would call the closure again and
  could take the other branch.
- A separate `step.try_run`: two ways to run a step, and `match step.run(…)` would still silently do nothing.
- Save the whole error chain or a typed error: more on the wire, and `Result<T, E>` as the value does it already.
