Verdict: pass

## Blocking

None. Round 1's blocking 1 is fixed by option (b): the `run` rustdoc (runner.rs:45-50), the handoff caveat and stop bullet, and the CHANGELOG entry now say the kill of every other process comes once stdout and stderr are closed, and that a `setsid` process holding them keeps the run open as process 1 too. This matches the code: `kill_and_reap_every_other_process` runs after `running` resolves and before `copy_sessions` and the result check (runner.rs:139-141).

The other fixes are checked too:
- Note 1: the spec's stop requirement now matches design 6 and the code.
- Note 2: `try_parse` exits 6 on a usage error with no `end.json`, and exits 0 for help and version (clap's `use_stderr`). The new test covers both.
- Note 5: `clap` is optional behind the default feature `cli`. The bin and `tests/runner.rs` need it. No other crate or script depends on `cicada-sandbox`'s features.

None of these fixes adds a new problem.

## Notes

1. Spec line 94 and design 5 still say the runner kills what is left "when the program has exited", with no mention of the pipes. They are not untrue, but the docs session could take the caveat's wording from the handoff, not from these.
2. Handoff line 13: "holding stdout or stdin" probably means stdout or stderr.
3. Design 7 does not list a usage error under `runnerFailed`. The handoff and CHANGELOG do, so the guide will be right.

## Not checked

I did not run tests, a build or clippy; the builder's report lists them. I also did not check the process-1 path, which no test covers, or Linux.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
