Verdict: ready for tasks

## Blocking

None.

## Notes

1. **Deadline clock and bound** (decision 1, spec "Still busy"). Use `std::time::Instant`, never `SqliteOptions::clock`: a manual store clock never moves, so the loop would never end. The deadline only stops new tries. A try that starts before it can still run about 3 × `busy_timeout`, because `Conn::begin` tries `BEGIN IMMEDIATE` 3 times. So "after the busy timeout" is only a lower bound. Write "starts no new try after the busy timeout". An existing upgrade test already covers it.
2. **Test** (decision 3). The 2 to 5 in 1,000 were seen under load: 24 CPU hogs, 6 fsync loops (worker-store-test-timing handoff). Without load, the test may pass before the fix too. If it needs child processes, 800 starts of the test binary slow every `cargo test`. Keep the gate's run small, put the full count behind a variable as `PROPTEST_CASES` does, and record the before and after counts under load in design.md.
3. **Jitter and busy check.** `cicada` has no random crate. Move `random_below` from `postgres/store.rs:546` into `store::support`; add no crate. The steps return `StoreError`, so check `is_busy` before `db_error` wraps the error, or downcast.
4. **proposal.md, What Changes**, still says "retry that step"; the decision retries the whole open. Fix the line.
5. **Docs.** The `busy_timeout` row in `docs/reference/stores.md` ("How long a write waits…") and the field's rustdoc now also limit the open's retries. Add one handoff line, or say why none is needed.

## Questions for the owner

- Q1: Move this change before `projection-store`? Both edit `sqlite/store.rs`, and this small one-crate fix sits behind 14 changes. My pick: yes.

## Not checked

- I did not reproduce the race or find which step returns busy.
- I did not read the pragmas sqlx runs when it connects.
- I ran no tests.
