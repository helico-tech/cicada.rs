Verdict: ready for tasks

## Blocking findings

None.

## Notes

1. member-probe-timeout spec, "A probe that hangs" (and design Tests, Member): a probe that never completes means the
   node never offered, so the pool does not know it and cannot mark it silent. Let the first round answer, as "A runtime
   that stops answering" does.
2. Decision 8 (slot form): the obvious parse, chrono's `parse_from_str` with the writer's format, accepts
   `2026-11-13T2:0:0Z`, `+2026-11-13T02:00:00Z`, `2026-11-13T 2:00:00Z` and second 60 (run against chrono 0.4.45),
   against the spec's "none for any other form". Say: parse with
   `cicada::time::parse_instant`, accept only when formatting back gives the header byte for byte; add an unpadded form
   to "Another form".
3. Decisions 3-4: every node start resets the capacity and the four settings, so a rolling deploy undoes an operator's
   `Resize { capacity: 0 }` pause or `Configure`. Fine (as `Scheduler::ensure`), but name it in the rustdoc and both
   handoffs.
4. Decision 3: "delete and create to change `maxWaiting`" drops the holders and restarts grant numbers at 1 unless
   `nextGrant` is carried over, which breaks the fencing of ADR 0058. Warn, or leave the advice out of the rustdoc.
5. Decision 8: `CopyHeaders` copies only the headers it names, so the slot follows onward only when the node names
   `cicada-slot`, and then `slot` gives `Some` downstream. Word the rustdoc as "carries a slot", not "a scheduled
   delivery".

## Questions for the owner

- Q1: should `Placement::ensure` also send `Alerts` when `state.alerts` is set? My pick: yes. Now a state's `alerts`
  counts at the create and is ignored after, unlike `Scheduler::ensure`, where a changed configuration takes effect. One
  branch, no contract change.

## Not checked

- No build or test run. The HTTP `ActorApi` path (schema check of `Configure` and `Rearm`) only read. No docs handoff yet.
