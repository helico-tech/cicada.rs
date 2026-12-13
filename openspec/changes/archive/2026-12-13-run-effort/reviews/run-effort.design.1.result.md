Verdict: not yet

## Blocking

B1. The break is named wrong (proposal `## Impact`, design `## Breakage`). Both say "BREAKING only through the contract snapshots". The code shows two more breaks:
- `HarnessSpec::ClaudeCode` gains a field in both crates. The enum is `#[non_exhaustive]`, but its variant is not, so a host's struct literal or a pattern without `..` stops compiling. The crates' own public tests do this: `crates/cicada-agents/tests/spec.rs:63` and `tests/run.rs:376,733,777`.
- The door now refuses a top-level `output_config` it used to forward. The design names this, but the proposal's What Changes and Impact do not.

Fix: name both in Impact, Breakage and the upgrade-note handoff. This is a text fix; no new round needed.

## Notes

1. The levels are already checked. The local `claude` is 2.1.346, the pinned version, and its `--help` lists `--effort <level>` with low, medium, high, xhigh and max. Record decision 1's check as done; no Docker run is needed for it.
2. Decision 1 does not say where `Effort` lives. `cicada-sandbox` has `schemars` only as a dev-dependency, while the agents' `HarnessSpec` derives `JsonSchema`. My pick: two enums, mapped in `container.rs::inputs` the way `PatchState` is.
3. Decision 3:
   - The snapshot check refuses a change at the same version even in update mode. The builder must delete the snapshots and record them again, as `door-outputs-end` did.
   - If 0.39.0 is released before this change lands, it needs version 6. `status.py` says "release now" once nothing is ready or in build, and this change is only described. Say what happens then.
4. The E2E needs `e2e/images/fake-claude/claude` changed, because the fake ignores its arguments. `tests/runner.rs` already saves the arguments to `args.txt`, and the agents test covers the run file. Simpler: drop the E2E part.
5. Door, decision 2:
   - Also check the top-level `output_config` keys in `sandbox-real-run`'s recording, which lands first and talks to the real API.
   - Say what the builder does if the scratchpad recording is gone.
   - The requirement's wording, "a key other than a string `effort`", misses a value that is not an object. The scenario covers it.

## Questions for the owner

None.

## Not checked

- No builds, tests or Docker.
- The raw recordings.
- Whether Claude Code sends a non-default level at the top level.
- Whether every model, Haiku included, accepts `xhigh` and `max`.
