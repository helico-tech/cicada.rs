Verdict: fix needed

## Blocking

1. `faults.rs:159` (`closed`, W7): a cut counts whenever it came. Stopping or killing the worker closes its open call, and `Cut` records that. So a worker with no time limit per call passes W7 and W4 in `complete-silent` (in `renew-silent` too, after the 30 s limit). Proof: a Python worker with no timeout gets "W7 pass … cut off by the worker after 12.01 s". Fixed: only a cut before `view.stopped` counts, with a unit test.
2. `launcher.rs:109` (`ended`), `scenario.rs:133,142`: "ended" means `sh` exited. When the command is not exec'd (`cd x && ./w`, `npm start`, `cargo run`), SIGTERM ends `sh` at once. The group then gets SIGKILL about 20 ms later, not 5 s later (decision 2), and `stop-during-sleep` passes a worker that breaks W3. Proof: a worker that releases a returned turn fails W3 when started with `exec python3 w.py`, and passes when started with `cd . && python3 w.py`. Fixed: ended means the group is empty (`kill -0 -<pgid>`), with a launcher test of a compound command.
3. `main.rs:31`: interrupting the referee leaks every worker. They run in their own groups, so Ctrl-C or SIGTERM never reaches them, and no `Drop` runs. Proof: SIGTERM to a full run of `exec sleep 378` left 25 `sleep` processes. Fixed: on SIGINT or SIGTERM, return from `main` so each `CommandWorker` drops.

## Notes

1. "Stops" and "abandoned" assume the worker polls at least every ~2.5 s. A slower poller passes "stops" wrongly and fails "abandoned" wrongly. Add this to the handoff caveats.
2. The self-test's client limit is 30 s, not `cicada worker`'s 10 s. W7 passes only because the Worker cuts calls itself.
3. The self-test passed 3 of 3 runs (11.05 s) on an idle machine.

## Not checked

Gate, E2E, skill tests, W8/W12 against the status and leases fixtures.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
