# Docs handoff for sandbox-mcp

Version: 0.36.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-sandbox` gets a second command, `cicada-sandbox mcp [--in /in] [--out /out] [--work /work]`: Claude Code's
local MCP server inside the agent's container, with the three built-in tools of ADR 0097 (parts 5, 6 and 9). The
runner (`cicada-sandbox run`) registers it as `cicada` for Claude Code with `--mcp-config` (a config file in the run's
own config folder) and `--strict-mcp-config`, so no other MCP server of the image counts. New public items: the module
`mcp` (`Server` with `open`, `new`, `serve`, `answer` and `tools`; `PROTOCOL_VERSIONS`, `SERVER_NAME`,
`ARTIFACT_MAX_BYTES`, `ARTIFACT_MAX_FILES`, `PROGRESS_MAX_CHARS`). Nothing breaks. Proven by the unit tests of
`crates/cicada-sandbox/src/mcp.rs` and by `the_runner_registers_the_server`, `the_server_cannot_start_without_the_run_file`,
`a_progress_report`, `a_refused_report` and `a_partial_result_left_behind_is_removed` in
`crates/cicada-sandbox/tests/runner.rs`. No guarantee row changes. No guide has a user for the crate yet (`agent-run`).

Checked once with the local Claude Code 2.1.346, with no API call (a fresh `CLAUDE_CONFIG_DIR`, no API key, and the
prompt `/context`, which Claude Code answers locally), and a schemars-shaped output schema with `$defs/Step` and
`$ref`s to it. Through the runner: Claude Code started the registered server, and `/context` listed
`mcp__cicada__submit_result`, `mcp__cicada__report_progress` and `mcp__cicada__add_artifact` from the server `cicada`;
the run ended `invalidOutput` as no result was given. Directly, with the server behind a logging wrapper: Claude Code
first sends `server/discover` (protocol `2026-07-28`), takes the `-32601` answer, then sends `initialize` with
`2025-11-25`, which the server answers with the same, then `notifications/initialized` and `tools/list`; the init line
says `{"name":"cicada","status":"connected"}`. Whether the API accepts a `$ref` into a nested
`#/properties/result/$defs/…` needs an API call, so it was not checked; on the loop's decision the server lists the
design's fallback instead: the output schema's `$defs` (and `definitions`) move to the tool schema's root `$defs`, and
every `$ref` to a definition is `#/$defs/<name>`, the common shape. The listed tool schema compiles and checks a value
with `jsonschema` in `a_schema_with_definitions`.

## 1. The crate in the map

**Where.** `AGENTS.md`, `Map`: the row of `crates/cicada-sandbox` (as `sandbox-runner`'s handoff, item 1, proposes it).
**Text.** Add: `mcp` (`cicada-sandbox mcp`, Claude Code's local MCP server with `submit_result`, `report_progress` and
`add_artifact`); `schema` (the output schema's validator and the check on a large stack, shared by the runner and
`submit_result`).
**Caveats.** None.

## 2. The built-in tools, for the sandbox guide (later)

**Where.** The container contract of the sandbox section (`sandbox-runner`'s handoff, item 3), when `agent-run` gives
the crate a user.
**Text.**

- Claude Code in the run has three built-in tools, from the MCP server `cicada` (in its stream
  `mcp__cicada__<tool>`). They touch only the run's own files; nothing reaches out.
- `submit_result {result}`: the agent's answer. Its tool schema holds the run's `outputSchema` under `result`, without
  `$schema` and `$id`; the schema's `$defs` and `definitions` move to the tool schema's root `$defs` (a name taken
  twice gets `_2`), so a `$ref` such as `#/$defs/Step` of a schema made by schemars or Pydantic keeps its target, and
  `#` becomes `#/properties/result`. Without an output schema `result` is any value. The answer is checked
  against the run's schema at once: one that does not match is a tool error naming its first 20 problems, and nothing
  is written, so the agent fixes it in the same run and calls again. A valid one is written to `/out/result.json`; the
  last valid call wins. With an output schema the run's `CLAUDE.md` ends with a line telling the agent to answer through
  `submit_result`.
- `report_progress {message}`: 1 to 2,000 characters; answers `ok`. The runner emits it as a `progress` event (stream
  `out`, with the call's tool use id as `item`) right after the call's result, and only when the result is not an
  error.
- `add_artifact {path, name?}`: copies a regular file at or below `/work` (symlinks resolved, so one cannot point out)
  to `/out/artifacts/<name>`, `name` defaulting to the file's name. A name is 1 to 100 characters of
  `A-Z a-z 0-9 . _ -`, not `.` or `..`; a file is at most 10 MiB; `/out/artifacts` holds at most 100 files, and a name
  used again replaces its file. Any refusal is a tool error naming the rule.
- `/out` gains `artifacts/`.

**Caveats.** The result is still checked by the runner at the end (`invalidOutput` when it is missing or does not
match), as the agent can also write `/out/result.json` itself. The artifact rules keep a well-meaning agent tidy and
are no security boundary: the agent's user can read any file it can and write `/out`; the run's output size limit is
the boundary (`agent-run`). Only Claude Code gets the tools; a `command` harness does not. The host's own MCP tools
come with `sandbox-door-mcp`.

## Blocking

None.

## Status

Ran `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p cicada-sandbox
--all-targets --all-features -- -D warnings`, `cargo test -p cicada-sandbox --all-features`,
`cargo test -p cicada-examples --test docs` and `openspec validate sandbox-mcp --strict`; results in the build report.
All prose above is proposed text; none is written.
