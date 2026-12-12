Verdict: pass

Reviewer: claude-opus-5-5, --same-family ("owner: no GPT (2026-11-28)").

## Blocking findings

None. All tasks are ticked and their work is in the diff. Every scenario has a test. No protected docs changed. The handoff is true to the code, and the versions are 0.36.0.

## Notes

1. `runner::run` is public, but `claude_config` registers `current_exe()` with `mcp`. A host that calls `run` from its own binary would register a binary without that command. The docs of `run` should say so. The module docs (runner.rs:1-8) also still leave out the MCP config, the `submit_result` line and the removal of the partial file.
2. Each problem line prints jsonschema's error, which includes the wrong value. A large value of the wrong type can make a tool result of megabytes. Consider capping each problem's length in `schema::problems`.
3. A line nested deeper than serde_json's limit of 128 levels gets `-32700` with `id: null`. Claude Code's call then waits until it times out.
4. `submit_schema` drops the root `$id`. A `$ref` that resolves through it (`step.json` pointing to a `$defs` resource that has its own `$id`) can no longer be resolved in the listed schema. Nested `$id` and `$dynamicRef` are not handled either. This is rare; one caveat line in the handoff would cover it.
5. The proposal's `Order` says "Before agent-spec", which has already landed. Merging into main conflicts only in CHANGELOG.md, as the note expects.

## Not checked

- I ran no tests and no gate.
- No API call: I did not check whether the API accepts the listed schema.
- I did not check whether Claude Code marks an MCP `isError` result as `is_error: true` in its stream. The refused-report path relies on that, and the runner tests use a fake `claude`.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
