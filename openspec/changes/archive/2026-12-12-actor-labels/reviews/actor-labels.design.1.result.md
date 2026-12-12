Verdict: not yet

## Blocking

1. **Merge overflow: wrong class, one case open** (design.md decision 1; its spec scenario). `Backend::commit` (store/mod.rs:380-388) and the actor-placement spec keep `StoreError::Invalid` for checks before the store is read. A check that reads the parent's row is `CommitResult::Rejected`, like a foreign child. Also open: does it refuse when the child exists already, whose labels are kept? Pick: `Rejected`, whenever this create's merge has more than 16, existing or not.
2. **"A create by address inherit[s] nothing" contradicts the change** (decision 4). `create_child_raw` is a create by address (ADR 0028), and `Target::child` uses it (flow.rs:3719). The ADR says flows get the same result, and the store sees only `child`. Drop the phrase.

## Notes

- `get actor` prints a one-row table (`Columns for ActorView`), so no "LABELS line" exists, and `get actors` lists only addresses. Simpler: follow `lastTurnAt` (app.md:503). `describe`, `-o json|yaml` and the TUI describe screen then show labels with no new code. Say whether a bad `--label` exits 2, as the pin does.
- Upgrade: a version-10 PostgreSQL node restarts an actor in place without `labels`, so the new life keeps the old labels. Name it, as migration 10 did. An older server also answers a `PUT` with labels with 400.
- Fixtures: a report with labels is a `valid` case, and `accepted` must name one. Decide now whether `{}` and `null` mean none. Pick: both do.
- The breakage list misses `ActorCreate`: it is public, and hosts build it for `complete_turn`.
- Size is at the limit. If it goes over, split off `Target::label`.

## Questions

- Should supervisor children get their own labels? Their entries carry none.

## Not checked

Only `openspec validate --strict` was run (passed). I did not fully read architecture.md, ADRs 0013, 0019, 0037 or the referee.
