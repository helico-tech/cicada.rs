---
id: worker-store-test-timing.code.1
kind: code
change: worker-store-test-timing
round: 1
base: 92b8dc36047fd223f34fb5e3349d25f06717fe21
head: b47b9ee78e5077d81431da0614d1ed24b964a84b
built-by: claude-opus-5-5
requested: 2026-12-12T10:46:36+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done worker-store-test-timing.code.1 <file>`.

## Note from the requester

Version: none (fast lane, tests only)

Builder: claude-opus-5-5. Head b47b9ee78e5077d81431da0614d1ed24b964a84b on feat/worker-store-test-timing.

Report:
- Cause: not slow registration but a failed worker. The test opened a new Store every 20 ms while the worker opened the
  same new SQLite file; two opens setting up a new file at once can fail at once with "database is locked" (no busy
  wait). The worker ended at ~16 ms; the poll did not check whether the worker still ran, so it waited 10 s. Under load
  1 in ~2,500 runs; two opens of a new file 2-5 in 1,000, of an existing file 0 in 1,000.
- Fix in crates/cicada-app/tests/worker_http.rs: one Store opened before the worker starts, polled through it; the
  wait stops when the worker ends and fails with its error; the 10 s limit stays. No other test polls a file so.
- Departure, own commit 35a11b31: `a_hook_error_stops_the_worker_and_exits_1` failed 5/300 under load: one first
  POST /leases sent before the stop, recorded by the server after the command returned. The test now waits 200 ms for
  that request to land before it counts. (The proposal named this test as the file's earlier flake.)
Checks under load (24 CPU hogs + 6 fsync loops, stopped after): store test 3000/3000, hook test 600/600, whole file
20/20 in a row then 200/200; fmt; clippy -p cicada-app --all-targets with and without --all-features -D warnings;
cargo test -p cicada-app --all-features with PostgreSQL 297 passed; without features 265. Not run: gate, workspace.
Docs: handoff says None.
