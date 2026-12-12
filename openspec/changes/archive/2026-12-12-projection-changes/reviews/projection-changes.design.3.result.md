Verdict: not yet

## Blocking

B1. A failing actor that another node writes never gets a hint (design.md decision 2; the spec's requirement).
By `app-projections` decision 4 (round 3), node A retries a failing actor only on a hint or when a scan lists it
behind, and drops it from the failing set once a full scan no longer finds it behind. If A's `rows` fails for X (a
time-out under load, a file, a transient error) while node B writes X's current snapshot into the served version,
A never writes X: no `changed`, and no resync cause fires. A page on A shows X's old rows until X changes again.
Fix: when a full scan drops a failing actor as no longer behind, send `changed` for it while the runner's version is
served (still "after the served rows changed", ADR 0102). Add a scenario.

## Notes

1. The requirement names `resync` only "after a completion or a resync of the actor feed". State decision 2's one
   rule there (served version or completeness changed; the scan after a feed `Resync` or store error; a lagging
   reader; the stop), and whose completion.
2. "Within 60 seconds" (decision 2; scenario "Another node completes the version") fails during a long scan, which
   nothing restarts. Say "at the start of its next scan".
3. Name the core stream type; make the core `ProjectionChange` `#[non_exhaustive]` like `ActorChange`.
4. The handoff misses `docs/operations.md` "Streams and proxies" (it says node stop does not end streams; this one
   does) and the HTTP contract in `docs/architecture.md`.
5. No scenario for the `resync` after an operator's removal, here or in `projection-remove`.

## Questions for the owner

None.

## Not checked

Earlier review results (on purpose); the `projection-store` worktree's code; browser `EventSource` behaviour beyond
the WHATWG text; nothing built or run.
