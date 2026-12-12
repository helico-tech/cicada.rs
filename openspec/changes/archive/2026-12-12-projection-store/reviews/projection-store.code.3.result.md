Verdict: pass

Same-family reviewer (claude-opus-5-5; owner: no GPT). Read the range-diff of round 2's commits against the rebased ones (only CHANGELOG.md differs), `git diff 34e32e37..183b4010`, the merged CHANGELOG section, and what main gained between the two bases (no file of `crates/cicada`).

## Blocking

None. Round 2 had no blocking findings. Its notes are taken: the 40,000-actor test counts the delete's granted advisory locks while it waits on the probe, the design on main (8edc9dd6) states the large removal's wait and the stripe count, the handoff's Status gives this round's checks, and the `read_rows` comments are merged. The CHANGELOG merge reads well: one `0.36.3 — unreleased` summary, the two cicada-agents entries, then the projections entry. The version is 0.36.3 everywhere. No protected docs in the diff.

## Notes

1. `tests/postgres/store.rs`, the polling loop: it runs inside the probe's open transaction. There PostgreSQL freezes `pg_stat_activity`'s list of backends at the first read. I checked this on the compose database: a backend that connects later stays unseen until `pg_stat_clear_snapshot()`. The test works because the delete reuses the pool's idle connection (min 1, no other user of the pool). If the delete ever got a new connection, the test would wait 30 s and fail. Fix: call `SELECT pg_stat_clear_snapshot()` before each poll, or poll the live `pg_locks` (`SELECT DISTINCT pid FROM pg_locks WHERE pg_backend_pid() = ANY (pg_blocking_pids(pid))`).
2. Same loop: if the delete fails before it waits (say `53200` after a regression on a default server), the test waits 30 s and says "the delete waits on the probe" instead of showing the delete's error. Checking `deleting.is_finished()` in the loop would show the error.
3. The branch is two commits behind main (8edc9dd6, 69c6a9c4). Neither touches a file of the branch.

## Not checked

The test suite and the gate (I took the builder's checks). The claim that the new assertion fails with one lock per actor. The default `postgres:17.5-alpine` run.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
