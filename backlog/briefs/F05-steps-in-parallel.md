# F05 — Steps in parallel

Source: developer-experience review, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A flow runs one step at a time: each `step.run` writes its entry and the turn ends. `wait_all` (`flow.rs:2413`)
waits for several requests to other actors, but two calls of the flow's own cannot run side by side. Fetching from
two services takes the sum of both.

## Change

As a user writes it (the design fixes the form):

```rust
let pages = step.all("fetch", urls.iter().map(|url| move |key: String| fetch(url.clone(), key))).await?;   // Vec<Page>
```

- The calls run at the same time in one turn. Each result gets its own entry (`fetch:0`, `fetch:1`, …), so a
  replay calls only those that had not finished.
- The design decides what one failed call means for the others (finish them and return each result, or fail the
  whole step), how retries count, the limit on how many calls one step may hold, and whether a tuple form for calls
  of different types is worth having.
- The turn's time limit covers them all; say so in the doc.

## Done when

- [x] A test on virtual time: three calls that each wait one second finish in about one second of virtual time.
- [x] A test: the node stops after two of three calls finished; the replay calls only the third.
      Decided on the design, 2026-12-24: this holds once a turn has saved the two, so after the third failed with an
      attempt left. A turn keeps its one commit: a node that dies while the third call runs calls all three again, with
      the same keys. There is a test of each case.
- [x] A test of the failure rule the design chose.
- [x] A test: a number of calls over the limit is refused with a clear reason.
- [x] The contract snapshots are updated if the journal changed. `docs/guide/actors.md` shows the step.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-examples --doc --test docs
```

## Out of scope

Parallel child flows: `request_flow` with `wait_all` does that already.

## Design

**What a user writes.** `all` takes a list of calls of one type, `both` takes two calls of different types:

```rust
let pages: Vec<Page> = step.all("fetch", urls.iter().map(|url| move |key: String| fetch(url.clone(), key))).await?;
let (user, orders) = step.both("load", |key| load_user(id, key), |key| load_orders(id, key)).await?;
```

Values come back in the order of the calls. Call `i` is an ordinary step with the id `fetch:i` and the key `<run
address>/fetch:i`; `both` uses `load:0` and `load:1`. So `main_result("fetch:1")`, `main_key("fetch:1")` and
`FlowState::result` work unchanged. An empty list returns an empty `Vec` and saves nothing.

**The failure rule.** A call that fails never stops one that is running: the turn waits for all of them.

1. All succeed: the turn saves an entry per call and arms the next `Continue`.
2. A call fails for good (permanent, or its last attempt): the turn saves the values and that failure. The step is
   over, and no call is tried again. `all` returns the error of the first failed call in the list, to catch or pass on
   as in F03.
3. Some calls finish and others fail with an attempt left: the turn saves the finished ones, logs the errors, and arms
   a `Continue` after the policy's pause. That turn calls only the others.
4. No call finishes, and all have an attempt left: the turn fails and is tried again, as for `step.run`.

To get each result, also of the calls that fail, let the closure return `Ok(Result<T, String>)`.

**Retries.** Every call has the attempts of `Flow::retry()` for itself. Case 3 ends in a new `Continue`, whose failure
count is zero, so the run keeps the count: a new field `tries` in the state. A call's attempts are `tries` plus the
failures of the `Continue`. The count is exact; the pauses start again from the policy's first after a case 4 that
follows a case 3. `rerun` is set in case 3, so `may_have_run()` stays true for the calls that ran.

**Limits.** At most 100 calls in one step, as for a wait. More calls, or more entries than the 1000 of the journal have
room for, are refused before any call runs: ``step `fetch` has 101 calls, at most 100 run at once``. The id has at most
97 characters. The turn's maximum duration (15 minutes by default) covers all the calls together, and a turn that
passes it saves none. The doc says so and advises a timeout inside each closure, which makes a slow call a case 3.

**What a crash loses: decided.** The brief asks for one turn, and also that a node that stops after two of three calls
finished leaves only the third to call. Both cannot hold for a node that dies *while the third runs*: a turn has one
commit, at its end, and an aborted turn is released with nothing saved (`executor.rs`). Then all three are called
again, with the same keys. What holds: after the turn that ended with two saved and the third failed, any node calls
only the third. This is accepted, with a test of both cases: the stop after a case 3, and the stop during the turn,
which calls all three. The doc says it, and sends calls too costly to repeat to `request_flow` with `wait_all`, where
each call commits by itself.

**On the wire.** No new entry kind: `step` and `stepFailed` entries with the ids above, in list order within one turn,
so `fetch:0, fetch:2, fetch:1` is possible after a case 3. The state gets `"tries": 1`, written only when it is not
zero, and cleared with every other save. `FLOW_VERSION` stays 3, which 0.41.0 has not released yet (ADR 0113).

**Replay.** `all` takes the entries at its place whose ids are its own, in any order. It calls what is missing only at
the end of the journal and only when none of them failed; elsewhere the turn is refused as changed flow code. The list
must have the same order on every replay: a `Vec` or a `BTreeMap`, never a `HashMap`. The doc warns.

**What breaks for users.** Nothing in code. The contract hash of every flow changes once more within 0.41.0, and a
struct literal of `FlowState` needs `tries`. Contract snapshots are recorded again.

**Not taken.**

- A turn per call, on helper actors of the run: survives a crash per call, but each helper has to replay the flow to
  find its closure, and each call costs a create and two more turns. `request_flow` with `wait_all` does it already.
- A save in the middle of a turn, in the core: serves the crash case too, but changes the guarantee that a turn commits
  once, all stores, the lease routes, the fixtures and the TypeScript worker. A task of its own if it is wanted.
- `Vec<Result<T, HandlerError>>` from `all`: every caller would have to collect it to get the common case.
- Stopping the other calls at the first failure: they may have acted, and nothing would say so.
- Trying the others again after one failed for good: up to minutes of retries for a step that has failed already.
- No `tries` field: each turn that saves something would give the failing calls their attempts again.
- One entry with a list of results: no result, key or time per call, and a new entry kind.
- A tuple form, `join("load", (a, b))`, for two to four calls: tried in a prototype. Rust then no longer infers the
  type of `key` in a closure that borrows it (`&key`), and the errors are hard to read. Three calls of different types
  return an enum from `all`.
- A limit on how many run at once: split the list, `for (i, part) in urls.chunks(10).enumerate()`, with an id per part.
