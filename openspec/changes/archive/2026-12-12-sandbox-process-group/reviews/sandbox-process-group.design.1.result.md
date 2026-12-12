Verdict: not yet

## Blocking

1. **The normal-exit scenario cannot test the kill.** In `specs/sandbox-events/spec.md`, "A background process after a normal exit" runs `sleep 30 &`. That `sleep` inherits the stdout and stderr pipes. `drive` reads both streams to their end before `child.wait()`, so the run waits the full 30 s and the `sleep` has already ended by itself (checked: `sh -c 'sleep 3 & exit 0' | cat` takes 3 s). Decide one of two: (a) the scenario uses `sleep 30 >/dev/null 2>&1 &`, and design 2 says that a process holding the output keeps the run open, as it does today; or (b) the harness also watches the program's exit, kills the group then, and reads the output to its end. My pick is (a): it is the smallest fix for a release blocker.
2. **The proposal and the design disagree.** `proposal.md` What Changes kills the group only on a drop or a failed emit. Design 2 and the spec also kill it after a normal exit. Add the normal exit to the proposal.
3. **Decision 3 can be read two ways and has no scenario.** "Dropped as soon as it finished or the output ended" can mean dropping an unfinished writer, which cuts the prompt short. Instead: when the output ends, finish the write (a BrokenPipe is fine), then drop the writer, then wait. Add a scenario: a program that closes its output and then reads stdin to its end gets the whole prompt, and the run ends.

## Notes

1. `sandbox-runner` decision 6 sends SIGTERM to the program's group from outside the run, and its task 5 says "use its group". This design keeps the group id private inside `run_program`. Either say here that `sandbox-runner` adds the way to reach the group, or fix that change's tasks.
2. `nix` 0.29 and 0.31.4 are already in `Cargo.lock`. Use 0.31, not a third version. Say that on non-Unix systems the harness kills only the program.
3. The guard should kill the group once and then disarm. A second kill later could hit a reused process group id.
4. The Why overstates the fix for Claude Code: a tool process that starts its own session leaves the group. Only `sandbox-runner`'s `kill(-1)` catches it.

## Questions for the owner

None.

## Not checked

Whether Claude Code's Bash tool starts its processes detached. Whether non-Unix builds matter.
