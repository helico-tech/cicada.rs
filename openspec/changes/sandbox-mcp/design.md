# Design

`cicada-sandbox mcp` is Claude Code's local MCP server with the three built-in tools of ADR 0097 (parts 5, 6 and 9):
`submit_result`, `report_progress` and `add_artifact`. They touch only the run's own files, so they run inside the
container; nothing reaches out. The runner registers the server. Built after `sandbox-runner`, in `cicada-sandbox`.
Version: a minor, nothing breaks.

## Decisions

1. **MCP by hand.** JSON-RPC 2.0 over stdio, one message per line: `initialize` (the server answers with the client's
   protocol version when it is one it knows, `2024-11-05`, `2025-03-26`, `2025-06-18` or `2025-11-25`, and otherwise
   the latest of those), `ping`, `tools/list` and `tools/call`. A request with another method gets `-32601`, a call of
   an unknown tool `-32602`, a line that is not JSON `-32700`; a notification (no `id`) never gets an answer, and one
   the server does not know, such as `notifications/cancelled`, is ignored (review B3). Not taken: an MCP crate (a
   large tree in a static binary for five methods).

2. **`submit_result`** takes `{"result": …}`. Its tool schema holds the run's output schema under `properties.result`,
   without `$schema` and `$id`; its `$defs` and `definitions` move to the tool schema's root `$defs` (a name taken
   twice gets `_2`, `_3`, …), so a `$ref` to a definition is `#/$defs/<name>`, and any other local `$ref` points inside
   `result` (`#` becomes `#/properties/result`). The loop chose this shape, the design's fallback, before the check
   with Claude Code, as it is the common one and needs no API call to trust (2026-12-12). So a schema made by schemars
   or Pydantic keeps
   its links (review B1); without an output schema, `result` is any value. The server checks `result` against the
   schema of `run.json`, as the runner does, on a thread with a large stack (as `cicada-axum`'s check), so a deep value
   cannot crash it. An invalid one is a tool error (`isError: true`) naming its first 20 problems, so the agent can fix
   it and call again. A valid one is written to `/out/.result.json.partial`, then renamed to `/out/result.json`; the
   last valid call wins, and the runner removes a partial file left behind. The runner still checks the result at the
   end. With an output schema, the runner ends its `CLAUDE.md` with a line that the answer goes through
   `submit_result`, and the tool's description says the same.

3. **`report_progress`** takes `{"message"}` (1 to 2,000 characters) and answers `ok`. It needs no channel to the
   runner: Claude Code's stream already holds the call and its result, and the runner emits a `progress` event (stream
   `out`) with the message on the `toolResult` of that call's item when it is not an error (review B2), so a refused
   message never shows as progress. Not taken: a file or a socket the runner follows (a second path for what the
   stream carries); emitting on the `toolCall` (before the server checked it).

4. **`add_artifact`** (kept, review Q1: ADR 0097 names it) takes `{"path", "name"?}`: it copies a regular file at or
   below `/work` (resolved, so a symlink cannot leave it) to `/out/artifacts/<name>`, `name` defaulting to the file's
   name. A name is 1 to 100 characters of `A-Z a-z 0-9 . _ -` and not `.` or `..`; a file is at most 10 MiB, and
   `/out/artifacts` holds at most 100 files (counted on disk); a name used again replaces the file. Any refusal is a
   tool error naming the rule. These rules keep a well-meaning agent tidy and are no security boundary: the agent's
   own user can read any file and write `/out`; the output size limit of the run is the boundary (`agent-run`).

5. **The runner registers it.** For Claude Code, the runner writes an MCP config with the server `cicada` (the runner's
   own binary, `mcp` with the run's paths) and passes `--mcp-config` and `--strict-mcp-config`, so no other server of
   the image counts. The door's MCP server joins this config later (`sandbox-door-mcp`).

6. **Checked with Claude Code once.** The builder runs the local Claude Code 2.1.346 once through the runner (Haiku,
   set up as `sandbox-events` records), with an output schema made by schemars that has a `$ref`, and a prompt that
   calls the three tools; it confirms that Claude Code accepts the protocol version the server answers and the tool
   schema, and writes what it saw in the handoff. If the API refuses the rewritten `$ref`, the server moves the
   schema's `$defs` to the tool schema's root instead. Nothing of that run is committed. As built: the loop allowed no
   API call, so the check ran locally (`/context`, answered by Claude Code itself), and the loop chose the root `$defs`
   of decision 2 without waiting for the API.

## Breakage

- Nothing breaks: a new command, a new part of the runner.
- Handoff: the built-in tools (names, inputs, bounds), `/out/result.json` and `/out/artifacts`, for the guide
  `agent-run` gives a user.

## Design review

Round 1 (`sandbox-mcp.design.1`, not yet): B1 local `$ref`s rewritten, checked with a schemars schema (decisions 2 and
6); B2 progress on a successful result (decision 3); B3 notifications, `-32700` and `-32602` (decision 1). Notes
taken: the artifact rules are no boundary and counted on disk, the line in `CLAUDE.md`, 20 problems and a large stack,
the partial file, `2025-11-25`. Q1 decided in the loop: `add_artifact` stays.
