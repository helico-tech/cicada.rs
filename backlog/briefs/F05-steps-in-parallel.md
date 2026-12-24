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

- [ ] A test on virtual time: three calls that each wait one second finish in about one second of virtual time.
- [ ] A test: the node stops after two of three calls finished; the replay calls only the third.
- [ ] A test of the failure rule the design chose.
- [ ] A test: a number of calls over the limit is refused with a clear reason.
- [ ] The contract snapshots are updated if the journal changed. `docs/guide/actors.md` shows the step.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-examples --doc --test docs
```

## Out of scope

Parallel child flows: `request_flow` with `wait_all` does that already.
