Verdict: pass

## Blocking findings

None.

## Notes

1. `crates/cicada-sandbox/src/claude_code.rs:16`: the edited rustdoc line is 127 columns. The rest of the code keeps to 120, but `cargo fmt` does not wrap comments, so the check does not catch it. Wrap it.
2. `crates/cicada-agents/src/run.rs:75-79`: the `AGENTS_VERSION` doc now names the spec's `effort`. Its closing clause still gives only the `command` door as the reason an older node stops claiming. It could add that a 0.38 node cannot read a spec with `effort`.

## Checked

- Door (`door/rules.rs`): the top-level `output_config` goes through the shared `check_output_config` under rule `field`. It passes `{"effort": <string>}` and `{}`. It refuses `format`, `task_budget`, an `effort` that is a number or null, a string, and null; each message names `output_config`. Tests cover both endpoints, and the upstream gets nothing on a refusal. The Claude Code request fixture carries a top-level `{"effort": "medium"}` and still passes.
- The two enums: the same five lowercase levels, both `#[non_exhaustive]`. The mapping `runner_effort` in `container.rs` matches every variant (it is inside the crate). `as_str` agrees with serde, and a test checks that.
- A run file without `effort`: `serde(default)` and `skip_serializing_if` are on the field. The existing run-file JSON test is unchanged. The new `run.rs` test compares the written JSON with no `effort` key. The existing runner test compares Claude Code's exact arguments and finds no `--effort`.
- An older runner refuses `effort`, because the harness has `deny_unknown_fields`. The new runner test shows a bad level ends `badInput`.
- Snapshots: `AGENTS_VERSION` stays 5. The files' `"version"` stays 6, as at the base (5 before the raise). The diff adds only `Effort` and the `effort` property. The door snapshot is unchanged.
- Every spec scenario has a test. All tasks are ticked. The changelog and the handoff match the code. No protected docs are edited. Versions are 0.39.0.

## Not checked

I ran no tests and did not record the snapshots again. I did not see the replay; I trust the builder's count of 122 bodies with 0 refusals. The real runs' recording was not replayed; the design allows that.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
