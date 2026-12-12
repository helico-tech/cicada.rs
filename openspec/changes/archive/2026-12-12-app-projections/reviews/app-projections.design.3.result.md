Verdict: not yet

## Blocking

B1. How hints and pages share the runner is open (design.md decision 2: hints "between pages and while idle", not how many). The feed yields one hint per commit, undeduplicated (`change.rs`, `Feed`). A runner that drains hints until none are left never reaches a scan's last page while hints outpace `rows`, so the version never completes: the spec's "A busy actor" (a commit per second, `rows` 3 s) fails. Do: between pages, take only hints already received, one call per address; a `Resync` during a scan (or the first at start) queues one more scan, never restarts this one.

B2. Two runner error paths lack a decision and a scenario (decision 4, second requirement): (a) a panic in `rows` ends the runner for every actor (the executor catches a turn's panic); make it that actor's error. (b) a store error while handling a hint: `projection-changes` decision 2 relies on a scan following it; say so.

## Notes

1. `TestActors`: an actor in back-off is behind but skipped; if "a scan finds nothing to do" counts it, `run_until_idle` never returns. Say "did nothing"; add a failing-actor scenario.
2. Say when an actor leaves the failing set (success, absent, unlisted by a full scan), or the status counts deleted actors.
3. Say `stop` ends the runner and a spawned `rows` call.
4. Filter names are `a-z0-9_`: a camelCase field (`endedAt`, Cicada's own style) cannot be a filter. Cheap to widen while `projection-store` builds; else the guide says it.
5. Size: seven decisions at the 5-task limit; on overflow, move the status (decision 6) to `projection-api`, its only user.

## Questions

None.

## Not checked

Nothing built or run; `projection-store`'s implementation beyond signatures; PostgreSQL; changes after `projection-remove` except `flow-runs-projection`'s proposal.
