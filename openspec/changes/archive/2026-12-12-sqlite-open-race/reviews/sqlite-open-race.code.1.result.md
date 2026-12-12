Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada/src/tests/sqlite/open_race.rs:82`: the test's `began` is taken before `while_busy` takes its own,
   so a try that `while_busy` rightly starts just under 300 ms can be recorded at 300 ms or a hair over, and
   `tries.iter().all(|at| *at < timeout)` fails. The window is microseconds, so it is unlikely, but it can flake under
   load. A fix: compare against `timeout` plus a few ms of slack, or start the clock in the first try.
2. The race test's default run (10 files, 80 opens) at the measured rate (19 of 8,000) catches a regression in about
   1 run of 6. The design chose a small default with `CICADA_OPEN_RACE_FILES` to raise it, so this is only for the
   record.
3. `while_busy` waits with `tokio::time::sleep` until a deadline in real time (`Instant`). On a paused runtime a busy
   open would loop with sleeps that return at once until 5 s of real time have passed. It is bounded and still correct,
   and the design chose real time on purpose. Worth a line in the rustdoc of `while_busy`.
4. Departure from decision 1: the busy check is a downcast of the `sqlx::Error` inside `Unavailable`, not a check
   before `db_error`. It is recorded in design.md, it reads SQLite's code and never the message, and
   `an_error_that_is_not_busy_ends_the_tries_at_once` covers the plain `Unavailable` that is not busy. Fine.

Checked: all three tasks are ticked and their work is in the diff. Both spec scenarios have tests: "Many opens" is
`opens_of_a_new_file_at_once_all_succeed`; "Still busy" is the locked-open test plus the `while_busy` timing test.
Every failure path of `connect` closes its connections. Errors that are not busy end at once, and a zero timeout makes
one try. `random_below` stays crate-private (`support` is `pub(crate)`). The version is 0.36.1 in Cargo.toml,
Cargo.lock (version lines only), both skills, plugin.json and openapi.json. The changelog has a Fixed entry under
`0.36.1 — unreleased`. No protected docs are edited. The handoff follows the template, its four test names exist, and
the stores.md `busy_timeout` row it targets exists.

## Not checked

No tests, clippy or gate were run. I did not reproduce the failure counts, test opens across processes, or trace in
SQLite's source why the WAL step skips the busy handler.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
