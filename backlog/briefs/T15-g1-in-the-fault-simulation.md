# T15 — G1 holds in the scenario that broke it, or the check says why it may

Source: the review of M13, 2026-12-26: a full `cargo test -p cicada-core` failed in
`tests::fuzz::guarantees::guarantees_hold_under_faults`. The same seed fails the same way on `2d723928`, before M13.
Read first: `crates/cicada-core/src/tests/fuzz/checks.rs` (`g1`), `faults.rs` (what writes `Removed`, `Claimed` and
`HandlerStart`), `simulation.rs`; G1 in `docs/architecture.md` and `docs/guarantees.md`; the ADRs on restart.

## Problem

`G1 broken: m1.1 started on script/b while m0.0.0 was running`. The shrunk scenario has one node: `a` sends `b` two
messages, the renewals of the node fail fifteen times, `a` and `b` are paused, and then `a` gets a message that restarts
`b` and sends it `m1.1`. The seed:

```text
cc 5a1c4d28a7d5fa588c3de8b42760cb050f10e57621242227fffda012490c8809
```

The scenario in full:

```text
nodes: 1, type_runs: 1
steps:
  Send { node: 0, to: 0, delay_ms: 1139, actions: [
    Send { to: 1, delay_ms: 0, actions: [Send { to: 1, delay_ms: 0, actions: [Sleep { ms: 1 }] }] },
    Send { to: 1, delay_ms: 0, actions: [Sleep { ms: 2700 }] }] }
  Advance(1.297s)
  Advance(2.842s)
  SetPaused { node: 0, to: 0, paused: true }
  SetPaused { node: 0, to: 1, paused: true }
  Send { node: 0, to: 0, delay_ms: 0, actions: [Restart { to: 1 }, Send { to: 1, delay_ms: 0, actions: [] }] }
  Advance(2.9s)
faults: Renew, nth 0, Burst(15), on the nodes 0, 1 and 2
```

Nobody knows yet which side is wrong. Two candidates, neither checked:

- The runtime starts a handler for a claim that a restart, or a lost lease, has ended already, while the next life of
  the actor runs.
- The check is too strict: a removal ends the turns that run, but not one that was claimed before the removal and whose
  handler starts after it.

The gate runs 2000 random cases each time, so it can turn red by this at any moment.

## Change

- Find the cause first, from the history of events of this scenario, and write it into the report and the commit.
- If the runtime is wrong: mend it, with a test on virtual time that fails before, and look for the same path with a
  delete, a lost lease, a second node and a worker over HTTP.
- If the check is wrong: make it say what G1 promises, no more and no less, and show with a test of the check that a
  real overlap in the same place is still caught.
- When it came in, and with which commit, as far as a few replays tell; whether 0.41.0 has it.
- The scenario becomes a named test beside `a_recreated_instance_is_a_new_instance`.
- What G1 promises does not change. If it seems it has to, stop and report `Stuck`: that is the owner's to decide.

## Done when

- [x] The report gives the cause, with the events that show it.
- [x] The scenario is a test, seen failing before the change and passing after it.
- [x] `PROPTEST_CASES=100000 cargo test -p cicada-core --lib tests::fuzz` passes, in full.
- [x] If users could meet it: a line in `CHANGELOG.md` that says when. (They could not: only the check was wrong.)

## Check

```sh
PROPTEST_CASES=100000 cargo test -p cicada-core --lib tests::fuzz
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
```

## Out of scope

Fewer cases, or a filter on the generator that leaves such scenarios out: they would hide it.
