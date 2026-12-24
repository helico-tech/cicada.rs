# F04 — A run waits for a named signal from outside

Source: developer-experience review, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A run can wait only for the reply to a request it sent itself: `Step::request` (`flow.rs:2150`) sends a message
with a `ReplyTo`, and `Step::wait` (`:2257`) parks the run until that reply comes; the request must be one of the
run's own (`:2242-2244`). Nothing lets someone outside tell a run something. A human approval took the newcomer a
helper actor of about 90 lines.

## Change

As a user writes it (the design fixes the names):

```rust
// in the flow
let approval: Approval = step.signal("approval").await?;
let late = step.signal_timeout::<Approval>("approval", Duration::from_secs(3600)).await?;   // Waited<Approval>

// from outside, through the handle of F01
run.signal("approval", &Approval { ok: true }).await?;
```

A new message of the flow actor carries the name and the value.

The design decides:

- a signal that arrives before the run waits for it: kept in the state and taken by the next wait for that name
  (recommended), with a cap on how many and how large;
- two signals of one name: in order, one per wait;
- a signal to a run that has ended: answered how;
- how the wait is written in the journal, so that a replay takes the same signal;
- the same signal sent twice with one message id counts once.

## Done when

- [ ] A test on virtual time: a run waits, the signal arrives, the run goes on with its value.
- [ ] A test: the signal arrives before the run reaches the wait; the wait returns at once with it.
- [ ] A test: `signal_timeout` returns the timed-out form when nothing arrives, and the value when it arrives in
      time.
- [ ] A test: the node restarts after the signal was taken; the replay sees the same value.
- [ ] A test: the cap on kept signals refuses one more with a clear reason and does not fail the run.
- [ ] The contract snapshots and a state sample are updated. `docs/guide/actors.md` has a section on signals with a
      human approval as its example.

## Check

```sh
cargo test -p cicada-actors --all-features flow
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A signal over HTTP and on the command line: F02.
