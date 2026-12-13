# Design

`sandbox-door-command`'s code review (2026-12-13) noted that a run copies its policy's `tools` and `app` into the
door's request whatever the harness (`run.rs`, where it builds `DoorRequest`): a host's own policy that answers a
`command` spec with MCP servers gives that run's door those tools, and the `secret` step reads their secrets, though
the spec's own check refuses a `command` spec that asks for tools (`tool.harness`) and the catalog answers none. It
also noted the `door` subcommand's stale help, and that only the E2E test shows a door without the LLM answering
`GET /ready`. Version: the unreleased 0.40.0; not breaking.

## Decisions

1. **Drop, not refuse.** `Checked::tools` (the run's own check of the policy's servers and app) drops `tools` and
   `app` from a `command` run's resolved policy, unchecked, before the check is saved, as `Checked::llm` drops the
   LLM section of a `command` spec without a profile. A host's policy that answers every spec the same keeps working,
   and the door of a `command` run gets no tools and reads no tool's secret. Not taken: refusing with `tool.harness`,
   which makes every host shape its answer per harness for tools the run could not use anyway.

2. **Saved checks.** A run saved before this change keeps its saved check on replay, as every replay does; the drop
   applies to checks made from now on. No version raise: the saved check's shape is unchanged.

3. **The help.** The `door` subcommand's help and its `--in` doc in `crates/cicada-sandbox/src/main.rs` name the door
   without the LLM part (only the `CONNECT` proxy, no key file read). `cicada-sandbox`'s help is in no generated
   reference.

4. **A unit test of `/ready`** on a door without the LLM part, beside the door's tests in
   `crates/cicada-sandbox/tests/door.rs` or `egress.rs`.

## Tests

`cicada-agents`: a host policy that answers a `command` spec with a profile with a server and an app section: the
saved check has neither, the door's request has no `mcp`, the secret step reads only the run token (a secret store
without the server's or app's secret, as `a_command_run_with_a_profile_gets_a_door_without_the_llm` does without a
key). `cicada-sandbox`: the scenario of `specs/sandbox-door`.

## Breakage

None. Handoff: the agents guide's sentence that the run gives the door the policy's tools says a `command` run's door
gets none; the docs-handoff of `sandbox-door-command` said "never set for a command run", which now holds for every
policy.
