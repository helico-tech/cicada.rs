# Design

A run uses its tools of remote MCP servers (ADR 0097, part 7): the node gives the door the run's servers, tools and
credentials, Claude Code is pointed at the door's `/mcp`, and the run's end says what was called. It builds on
`sandbox-mcp-catalog` (`Resolved.tools`) and `sandbox-door-mcp` (the endpoint, `DoorFile.mcp`, `DoorUsage.mcp`).
Crates: `cicada-agents`, `cicada-sandbox`, `cicada-e2e`. Version: the unreleased one.

## Decisions

1. **The credentials.** The run's `secret` step, which reads the LLM key before the pools without keeping it, also
   reads each resolved server's `secret` from the `SecretStore`; one that is missing, or a store that fails, ends the
   run `notStarted` with `EndReason::Door`, naming the secret, as a missing LLM key does. `DoorContainer::inputs` reads
   them again and writes each as a secret file `/in/mcp-<server>.key` on the door's tmpfs, with the LLM key; none is
   in the journal or the request.

2. **The door's servers.** `DoorRequest.mcp: Vec<ResolvedServer>` (default empty), from `Resolved.tools`, converted
   to the door's `McpServer` with its `credential_file` by `DoorContainer::inputs` and written into `/in/door.json`.
   The run's journal already holds `Resolved`, so a replay writes the same servers.

3. **Claude Code's config.** For every run with a door, the runner adds the server `door` to Claude Code's MCP config
   beside `cicada`: `{"type": "http", "url": "<door url>/mcp", "headers": {"Authorization": "Bearer <token>"}}`.
   Without tools the door lists none. Not taken: a flag in the run file, as `sandbox-egress-run` decided for the
   proxy; Claude Code connects to the door once and lists nothing, which costs a request.

4. **The end.** `DoorRead::Read` gains `mcp` (serde default), copied from the usage's `mcp` into
   `RunEnd.mcp: Option<RunMcp { tools }>`, the calls and errors per `<server>/<tool>`; refusals by rule stay in
   `RunEnd.llm.refusals`.

5. **Docker.** The catalog takes `https` only (or `http` to loopback), and the door trusts only the public roots, so a
   fake MCP server in Docker would need a certificate the door trusts. The E2E checks the wiring without one: the run's
   catalog names a server whose host does not resolve, with one tool, and the fake `claude` asks the door's `/mcp`
   with the token from its MCP config: `tools/list` answers no tool (the server failed its list), a call of the listed
   tool is a tool error naming the cause, a call of another is `-32602`, and the end counts the call and its error. The
   door's own tests cover a working call (`sandbox-door-mcp`). Not taken: a CA file for the door, a feature no host
   asked for yet (a proposal when one does).

## Tests

`cicada-agents`: the `secret` step reads each server's secret and ends `notStarted` (`door`) naming a missing one; the
door's inputs hold the servers in `door.json` and a key file per server with a secret, none for one without; a replay
writes the same; the end's `mcp` matches a `usage.json` with one, and an old journal's `DoorRead::Read` without it
reads as none. `cicada-sandbox`: with a door, Claude Code's MCP config holds `door` with the URL and the token beside
`cicada`; without a door, only `cicada`. E2E (`AgentRunDockerTest`) as decision 5.

## Breakage

- New public items: `DoorRequest.mcp`, `RunEnd.mcp`, `RunMcp`. The contract snapshots are regenerated;
  `AGENTS_VERSION` rises again only if 0.37.0 is released before this lands. The run file is unchanged.
- Handoff: the agents guide (a run's tools in use: the secrets on the nodes, the door's names `<server>__<tool>`
  as Claude Code shows them, `mcp__door__…`, `RunEnd.mcp`), operations (each MCP server's secret on every node, the
  server reachable from the egress network).
