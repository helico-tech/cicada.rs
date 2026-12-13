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
   and the door of a `command` run gets no tools and reads no tool's secret. The marks the policy gave stay in
   `resolved.marks`, so they still reach the run's record and the trifecta check of later runs' stored inputs: the
   safe side, as with the dropped LLM section (round 1, note 1). Not taken: refusing with `tool.harness`,
   which makes every host shape its answer per harness for tools the run could not use anyway.

2. **Saved checks.** A run saved before this change keeps its saved check on replay, as every replay does; the drop
   applies to checks made from now on. No version raise: the saved check's shape is unchanged.

3. **The help and the rustdoc.** The `door` subcommand's help, its `--in` doc and the module doc of
   `crates/cicada-sandbox/src/main.rs` name the door without the LLM part (the `CONNECT` proxy and `/mcp` from
   `door.json`'s `mcp`, no key file read; a `command` run's door now gets no `mcp` from the run); `cicada-sandbox`'s
   help is in no generated reference. The rustdoc of `AgentRun` (`run.rs`), of `Resolved::tools` and `Resolved::app`
   (`policy.rs`) and of `Checked::tools` (which says "whatever the harness") says a `command` run drops them (note 3).

4. **A unit test of `/ready`** on a door without the LLM part, in `crates/cicada-sandbox/tests/egress.rs`, whose
   helper already starts a door with no key file (note 5).

## Tests

`cicada-agents`: a host policy that answers a `command` spec with a profile with a server and an app section: the
saved check has neither, the door's request has no `mcp`, the secret step reads only the run token (a secret store
without the server's or app's secret, as `a_command_run_with_a_profile_gets_a_door_without_the_llm` does without a
key). The `command` case of `a_host_policys_bad_server_is_refused_with_the_cause` and
`a_host_policys_bad_app_section_is_refused_with_the_cause` (`crates/cicada-agents/tests/run.rs`) now passes the check
with no server and no app section saved; those tests keep their `claudeCode` case and assert the new outcome for
`command` (round 1, B1). `cicada-sandbox`: the scenario of `specs/sandbox-door`.

## Breakage

No API, wire or version change, but two behaviours of 0.39.0 change, each a CHANGELOG line under 0.40.0 (note 4): a
host policy's tools no longer reach a `command` run's door at `/mcp`, and a bad server or app section in a host
policy's answer to a `command` spec no longer refuses the run. Handoff: in `docs/guide/agents.md`, the sentence that
the run checks the tools again and refuses a bad one with `tool.invalid` (about lines 418-421) holds for `claudeCode`
runs only, and "the catalog gives it no tools" (about lines 499-500) holds for any policy (note 2).

## Design review

Round 1 (`door-without-llm-tools.design.1`, not yet): B1 the kept scenario limited to `claudeCode` runs, and the two
tests whose `command` case changes named. Notes taken: the marks kept, the guide's sentences, the rustdoc, the
CHANGELOG lines and the test's place. No second round: the fixes are the spec's scenario and the design's text.

## Build

Corrected while building: the door answers `GET /ready` with 204, not 200 (the live `Ready` scenario), and a door
without the LLM part serves `/mcp` from its `mcp` as well as the proxy (decision 3).
