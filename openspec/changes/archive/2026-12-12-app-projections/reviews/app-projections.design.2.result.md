Verdict: not yet

**Blocking**

B1. Busy actors starve and a rebuild can stall (decision 2, "none Stale"; `projection-store` decision 3). The store takes only a result of the current version, so an actor that commits more often than `rows` takes is `Stale` every try: its rows stay at its last quiet snapshot (a new actor has none), and one `Stale` blocks completion. The proposal's own case is one: a running run whose row reads a file, fed progress every 2 s by its container. Pick: the store also takes a result of the current life not older than the handled one (`projection-store` decision 3, ADR 0102); rows trail by one call, scans complete. Else count `Stale` as done and document the freeze.

B2. Contradiction: the first requirement and "A new version is built beside the old" complete when a scan "finds nothing behind"; decision 2 and "Steady commits…" after a scan that replaced all it found. Use the decision's rule.

B3. Error paths without scenarios: start refusals (decision 1, `App`'s unhosted source); an old cursor, an undecodable row, three `Superseded` (decision 5); a `rows` time-out, a store outage ending a scan (decision 4).

**Notes**

1. Does a hint skip the back-off ("as in the scan")? Pick: a new snapshot is tried at once.
2. Start should also refuse `VERSION` 0 and malformed source names. `pool_warning` needs hosted types: `serve --types none` never warns.
3. `flow-runs-projection` weighs a run's end from its last turn, and labels as filters; no `last_turn_at` and a const `FILTERS` close both. Say so there.
4. Decision 5 omits old code reading a newer complete version.
5. Size is at the limit: past 5 tasks, split off the read. Name the E2E class, or none.

**Questions**

Q1 (B1): reopen the ready `projection-store`? Pick: yes, before it lands.

**Not checked**: builds, tests, `projection-store`'s worktree.
