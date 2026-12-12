Verdict: pass

## Blocking findings

None.

## Checks

- Tasks: all three ticked, and the diff holds their work. The store test opens one `Store` before the worker starts and polls through it. The wait ends early, with the worker's error, if the worker ends. The 10 s limit stays. The report gives the cause.
- Scope: only `crates/cicada-app/tests/worker_http.rs` changed, plus the change's own tasks and handoff. No library code, version, CHANGELOG or protected docs changed. The hook-test fix sits in its own commit (35a11b31) and the report names it. Task 2's "20 in a row" check needed it.
- Other polls: the other `Store::sqlite` opens in `app.rs` and `tasks.rs` run only after the command has ended. None polls a file while a node opens it, so nothing else has this race.
- Docs handoff: present and true to the code at head. "None for users" and Blocking "None" both hold.

## Notes

1. The cause sits partly in the store. Two processes that open a new SQLite file at the same moment can fail at once with "database is locked", without waiting out the busy timeout. On one host, `serve` plus an operator command, or two workers, could hit this on a fresh file. Out of scope here. If the owner cares, it is a one-line note for a later SQLite-store proposal.
2. The hook-test fix is a fixed 200 ms pause, not a wait on a signal. It is fine for a test, and it was measured at 600/600 under load. Much heavier load could still let a late request land after the count.
3. `system.types().await.unwrap()` now fails the test on a read error, where the old poll ignored errors. That is fine: in WAL mode (SQLite's write-ahead log) readers do not wait for writers, and real errors now show.

## Not checked

I ran no tests, did not reproduce either race, and did not check gate evidence. Builders run no gate (ADR 0083).

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
