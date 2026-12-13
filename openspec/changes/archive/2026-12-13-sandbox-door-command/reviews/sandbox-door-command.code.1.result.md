Verdict: pass

## Blocking

None.

## Notes

1. `crates/cicada-agents/src/run.rs:984-986`: the door's request copies `resolved.tools` and `resolved.app` whatever the harness. A host's own policy that answers MCP servers for a `command` spec with a profile now gets them served on that run's door, and the `secret` step reads their secrets. The program has the run token through its proxy variables, so it could call `/mcp`. The catalog never does this (`tool.harness`), but decision 3 says MCP stays with `claudeCode`, and the handoff's "`mcp`, never set for a command run" holds only for the catalog. Suggest one line in a later proposal: drop or refuse a policy's tools for a door without the LLM part, as `Checked::llm` drops a `command` spec's section.
2. `crates/cicada-sandbox/src/main.rs:46` and the `--in` arg doc: the `door` help still says it serves the LLM with the real key of `keyFile`. The LLM part is now optional.
3. Only E2E proves that a door without the LLM answers `GET /ready` (sandbox-door "Ready"). The unit test `a_door_without_the_llm_tunnels_...` shows `Door::open` works with no key file, but it never asks `/ready`.

Checked and sound: `door_files` leaves out the key secret and `/in/key` when `without_llm` is set. `a_command_run_with_a_profile_gets_a_door_without_the_llm` proves this, because its store has no `anthropic-key` and the run still completes. The `secret` result is the token only. Without an upstream, `answer` gives 404 (`path`) for both LLM endpoints after the token check (tests/egress.rs). The upstream's host is still refused for a `command` profile (`egress.invalid` comes before `egress.door`; tested with `WithEgress`). A file with the LLM part reads and writes the same as before: the optional fields have `default` and `skip_serializing_if`, the field order is unchanged, `format` is 1, and `prices: Some({})` still writes `{}`. An old `DoorRequest` reads with `without_llm: false` (tested). Each spec scenario has a test. The versions (Cargo, skills, plugin, openapi) are 0.39.0, `AGENTS_VERSION` is 5, the snapshots were recorded again, the CHANGELOG is filled in, no protected docs were touched, and the handoff matches the code.

## Not checked

I ran no tests, no Docker and no E2E (the builder reports `AgentRunDockerTest` 13 passed). I did not look at the gate evidence or PostgreSQL. I did not check the doc comments word for word.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
