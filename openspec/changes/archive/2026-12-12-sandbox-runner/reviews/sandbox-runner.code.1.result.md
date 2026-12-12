Verdict: fix needed

## Blocking

1. `runner.rs:117-142` with `harness.rs:241`; `docs-handoff.md:71`; `runner.rs:45-47`; `CHANGELOG.md:56`. As process 1, the runner kills every other process only after `running` resolves. `drive` resolves only when stdout and stderr close, and its `killpg` reaches only the program's group. So a `setsid` process that holds the program's stdout still keeps the run open as process 1, until a stop. The handoff caveat says this happens only when not process 1. The `run` rustdoc and the CHANGELOG say "kills every other process once the program has exited", as design 5 does. Fixed: either (a) as process 1, kill every process as soon as the program exits; or (b) make the handoff, the rustdoc and the CHANGELOG say that as process 1 too, such a process keeps the run open until it closes the pipes or the run is stopped. (b) is smaller.

## Notes

1. Your SIGTERM question: they disagree. Spec line 104 says SIGTERM to the group, then SIGKILL after 3 s. When not process 1, the code drops the run, so SIGKILL comes at once (design 6). Fix the spec sentence in this round.
2. Usage errors from clap exit 2, the code of `badInput`, but write no `end.json`.
3. A known kind with an extra unknown field stays the known kind and loses the field when encoded again.
4. On macOS the 50 ms `killpg` repeats after the leader is reaped, so a reused pid could be hit. This is unlikely.
5. `clap` is a dependency of the library, but only the binary uses it.

## Not checked

No tests, build or clippy. The process-1 path, which no test covers. The Claude Code import, `safe.directory` on a mount owned by another user, and Linux.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
