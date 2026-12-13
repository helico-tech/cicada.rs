# Docs handoff for sandbox-mcp-run

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A Claude Code run now uses its tools of remote MCP servers (ADR 0097, part 7). The run's `secret` step reads, besides
the LLM key, the secret of each of the run's MCP servers that has one, once and without keeping it; a missing secret, or
a store that fails, ends the run `notStarted` (`door`) naming the secret, before any pool is asked, and so do the
door's files (`door.json` and every key) over the 1 MiB of its `/in`, naming their size. The door gets the run's
servers and tools in `door.json`, and each server's secret as the secret file `/in/mcp-<server>.key`, trimmed of
whitespace at both ends; a server without a secret gets no file and is called without `Authorization`. The run's check
also refuses a server given twice, or a tool given twice in one server (`tool.invalid`). The runner adds the server
`door` to Claude Code's MCP config beside `cicada`, for every run with a door: the door's `/mcp` over HTTP with the run
token as bearer. The run's end gains `mcp`: each tool's calls and the door's own errors, per `<server>/<tool>`.

Public items in `cicada_agents`: `DoorRequest.mcp: Vec<ResolvedServer>`, `RunEnd.mcp: Option<RunMcp>`, `RunMcp`
(`tools: BTreeMap<String, ToolCalls>`) and `ToolCalls` (`calls`, `errors`). The run file is unchanged.

Proven by `the_door_gets_the_servers_and_their_credentials`, `a_missing_credential_ends_the_run_before_its_pools`,
`door_inputs_over_their_bound_end_the_run_before_its_pools`, `a_replayed_run_gives_its_door_the_saved_servers`,
`a_host_policys_bad_server_is_refused_with_the_cause` (two new cases) and `the_ends_mcp_is_what_the_door_called` in
`crates/cicada-agents/tests/run.rs`; `a_doors_mcp_calls_are_read_per_tool` in `crates/cicada-agents/src/usage.rs`;
`claude_codes_mcp_config_holds_the_door_with_a_door` in `crates/cicada-sandbox/tests/runner.rs`; and the step
`a_runs_tools_go_through_its_doors_mcp` of `AgentRunDockerTest`. The pinned Claude Code (2.1.346) was recorded against a
listener standing for the door in `openspec/changes/sandbox-mcp-run/recording.md`. No guarantee row changes.

## 1. The agents guide: a run's tools in use

**Where.** `docs/guide/agents.md`, the section on MCP servers and the catalog's `mcp` (from `sandbox-mcp-catalog`'s
handoff), after the catalog's entries.
**Text.** A Claude Code run that asks for tools reaches them through its door. Put each server's secret into the secret
store of every node that hosts the runs (`AgentRuns::with_secrets`), under the name the catalog's `secret` gives;
the node reads it at the run's start, and a run whose secret is missing ends `notStarted` with the reason `door`,
naming the secret, before it takes a pool's permit. The value is sent as `Authorization: Bearer`, trimmed of whitespace
at both ends; a server without a `secret` is called without `Authorization`. The agent never sees the URL or the
credential. Claude Code sees the door as its MCP server `door`, and each tool as `mcp__door__<server>__<tool>`
(the door lists it as `<server>__<tool>`); Claude Code defers MCP tools behind its tool search, and waits for the
door's list before its first turn. A tool the server does not offer, or a server that does not list its tools within
30 seconds, is missing from the list without an error, and the door's log says why; a call the door could not complete
comes back as a tool error whose text begins `the door could not call`, while a server's own error comes back as the
server sent it. The run's end has `mcp`, the calls and the door's own errors per `<server>/<tool>`
(`RunEnd::mcp`, `RunMcp`, `ToolCalls`); a call of a tool outside the run's list is refused and counted in
`llm.refusals` as `mcpTool`, and a request without the run token as `mcpToken`.
**Caveats.** The credential is a bearer token; no OAuth flow. The door follows no redirect, so a server whose URL
redirects fails every call: give its final URL. A `command` run has no door, so it cannot ask for tools
(`tool.harness`). A server's list is asked once per run and kept, so a tool the server adds during a run is not seen.

## 2. Operations: the MCP servers on the nodes

**Where.** `docs/operations.md`, the section on agent runs and their doors (the secret store and the egress network).
**Text.** Each MCP server of the catalog needs its secret, when it has one, in the secret store of every node that
hosts the runs, beside the LLM key. The door reaches the server from the catalog's egress network, so the server's host
must be reachable there; the door's `/in` holds `door.json` and every key, at most 1 MiB together, else the run ends
`notStarted` (`door`) naming the size. Rebuild the door and agent images together at 0.37.0: a door image older than
the door's `/mcp` refuses a `door.json` with `mcp` and exits 2, so a run with tools fails (`door`); an agent image older
than this change runs Claude Code without the server `door`, so the run's tools are silently missing.
**Caveats.** None.

## 3. Upgrading

**Where.** `docs/how-to/upgrading.md`, the 0.37.0 notes on the agent images.
**Text.** Add to the images' line: rebuild the door and agent images together, for the reasons in 2; and put each MCP
server's secret on every node that hosts the runs before runs ask for its tools.
**Caveats.** The changelog's 0.37.0 paragraph holds the same line.

## 4. The architecture

**Where.** `docs/architecture.md`, the `cicada-agents` row or the agent run's paragraph, after the door's MCP endpoint
(`sandbox-door-mcp`'s handoff, item 1).
**Text.** The node writes the run's MCP servers and tools into the door's `door.json`, each credential as a secret file
`mcp-<server>.key` read from the secret store at the door's create, and the runner points Claude Code at the door's
`/mcp` as its MCP server `door`; the run's end reports the door's MCP calls (`RunEnd.mcp`).
**Caveats.** The `sandbox-door-mcp` handoff's caveat "nothing writes `mcp` into a run's `door.json` until
`sandbox-mcp-run`" is now past: drop it.

## Blocking

None.

## Status

Built on `main` at `2664f858`. Checks, all passed: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
-- -D warnings`; `cargo clippy -p cicada-agents` and `-p cicada-sandbox --all-targets --all-features -- -D warnings`;
`cargo test --workspace` with PostgreSQL (5231 passed, 0 failed); `cargo test -p cicada-agents --all-features` and
`-p cicada-sandbox --all-features`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-mcp-run --strict`;
and `AgentRunDockerTest` on this Mac's Docker (11 passed, 0 failed). All text above is proposed; no protected prose is
written.
