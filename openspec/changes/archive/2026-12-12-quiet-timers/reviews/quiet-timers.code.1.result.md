Verdict: pass

## Blocking findings

None.

## The changed existing tests

Each still proves what it proved. Cancelled and purged messages keep the store default, and a failed one is listed
(`Retention::rule_for`; conformance `retention_cancelled_and_purged_messages_keep_the_store_default`). So for a
message that was really sent, `hidden` means only "ended done".
- `node_down.rs` forged/redriven, `placement.rs` early check, `scheduler.rs` retried tick: these are equivalent. The
  redriven and retried copies also show that they keep the retention.
- `node_down.rs` replay: after the abandoned claim, the same id is pending at attempt 1. It is then hidden, with one
  alert. Only the replay can have finished it.
- `placement.rs` quiet node: superseded checks still read `Cancelled`, so counting the hidden ones gives the old count.
- `placement_duplicate.rs` (three tests): the observer counts terminal turns, and a reschedule is left out, as before.
  `machine` nodes host no actor, so every pool turn runs on the observed node. The first test also checks 5
  `Duplicate` and 0 `Offer` listed.

## Notes

1. `placement_member.rs` writes `status().is_none()` and its own listing inline instead of `common::hidden`/`listed`.
   The containers `tests/actor.rs` repeats `listed`.
2. The doc comment of `hidden` could say that it is also true for an id that was never sent.
3. The comment on `Handled` could say that it sees only the test node's turns.

Checked: the tasks; a test for each of the four scenarios; one send site per message, as decision 1 says; the doc
comments; the CHANGELOG; the versions (0.36.1); the handoff against the code (no protected docs touched).

## Not checked

I ran no tests, gate, PostgreSQL or E2E. I trusted the builder's report that the contract snapshots are unchanged.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
