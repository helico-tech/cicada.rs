# Design

A run uses its tools of remote MCP servers (ADR 0097, part 7): the node gives the door the run's servers, tools and
credentials, Claude Code is pointed at the door's `/mcp`, and the run's end says what was called. It builds on
`sandbox-mcp-catalog` (`Resolved.tools`) and `sandbox-door-mcp` (the endpoint, `DoorFile.mcp`, `DoorUsage.mcp`).
Crates: `cicada-agents`, `cicada-sandbox`, `cicada-e2e`. Version: the unreleased one.

## Decisions

1. **The pinned Claude Code, recorded.** A one-off recording in this change's folder, as `sandbox-egress-run`'s was,
   with no key: the `claude-code` image's Claude Code with the runner's MCP config (`door` at a local listener's
   `/mcp` with a bearer token, the proxy variables and `NO_PROXY` set as the runner sets them) shows whether
   `initialize` and `tools/list` go straight to the listener with the token, which protocol version it asks, whether
   it tries `GET /mcp` and takes a `405`, and whether it waits for the tool list before its first turn. If it does not
   reach the listener directly with the token, the builder stops and reports (round 1, B3).

2. **The credentials.** The run's `secret` step, which reads the LLM key before the pools without keeping it, also reads
   each resolved server's `secret`, when it has one, from the `SecretStore`; one that is missing, or a store that fails,
   ends the run `notStarted` with `EndReason::Door`, naming the secret, as a missing LLM key does.
   `DoorContainer::inputs` reads them again and writes each as a secret file `/in/mcp-<server>.key` on the door's tmpfs,
   trimmed of whitespace at both ends (the door trims only the end, and `sandbox-app-tools`' route both: its code review
   1, note 1), with the LLM key; a server without a secret gets no file and its `credential_file` is none
   (`sandbox-door-mcp` calls it without `Authorization`; round 1, B2). None is in the journal or the request. The
   inputs' bound, `IN_BYTES`, covers `door.json` and every key: over it, the run ends `notStarted` (`door`) naming the
   size, and its comment says so (round 1, note 4).

3. **The door's servers.** `DoorRequest.mcp: Vec<ResolvedServer>` (default empty), from `Resolved.tools`, converted to
   the door's `McpServer` with its `credential_file` by `DoorContainer::inputs` and written into `/in/door.json`. The
   run's journal already holds `Resolved`, so a replay writes the same servers. `ResolvedServer::check`, the run's
   `tool.invalid`, also refuses a server given twice and a tool given twice in one server, as the door would exit 2 on
   them (`sandbox-mcp-catalog`'s code review 1, note 2).

4. **Claude Code's config.** For every run with a door, the runner adds the server `door` to Claude Code's MCP config
   beside `cicada`: `{"type": "http", "url": "<door url>/mcp", "headers": {"Authorization": "Bearer <token>"}}`.
   Without tools the door lists none. Not taken: a flag in the run file, as `sandbox-egress-run` decided for the
   proxy; Claude Code connects to the door once and lists nothing, which costs a request.

5. **The end.** `DoorRead::Read` gains `mcp` (serde default), copied from the usage's `mcp` into
   `RunEnd.mcp: Option<RunMcp { tools: BTreeMap<String, ToolCalls { calls, errors }> }>`, per `<server>/<tool>`;
   refusals by rule stay in `RunEnd.llm.refusals`.

6. **Docker.** The catalog takes `https` only (or `http` to loopback), and the door trusts only the public roots, so a
   fake MCP server in Docker would need a certificate the door trusts. The E2E checks the wiring without one: the run's
   catalog names a server at a `.invalid` host, with a secret and one tool, and the fake `claude` asks the door's `/mcp`
   with the token from its MCP config: `tools/list` answers no tool (the server failed its list), a call of the listed
   tool is a tool error naming the cause (`sandbox-door-mcp` answers an unreachable server so), a call of another is
   `-32602`, the server's key file reached the door, and the end counts the call and its error. The door's own tests
   cover a working call (`sandbox-door-mcp`). Not taken: a CA file for the door, a feature no host asked for yet (a
   proposal when one does).

## Tests

The recording of decision 1. `cicada-agents`: the `secret` step reads each server's secret and ends `notStarted`
(`door`) naming a missing one; the door's inputs hold the servers in `door.json` and a key file per server with a
secret, none for one without; inputs over `IN_BYTES` end `notStarted` (`door`); a replay
writes the same; the end's `mcp` matches a `usage.json` with one, and an old journal's `DoorRead::Read` without it
reads as none. `cicada-sandbox`: with a door, Claude Code's MCP config holds `door` with the URL and the token beside
`cicada`; without a door, only `cicada`. E2E (`AgentRunDockerTest`) as decision 6.

## Breakage

- New public items: `DoorRequest.mcp`, `RunEnd.mcp`, `RunMcp`, `ToolCalls`. The contract snapshots are regenerated;
  `AGENTS_VERSION` rises again only if 0.37.0 is released before this lands. The run file is unchanged.
- Images: a door image older than `sandbox-door-mcp` refuses a `door.json` with `mcp` (unknown field) and exits 2, so
  a run with tools fails (`door`); an agent image older than this change runs without the server `door`, so its
  tools are silently missing. Both are rebuilt with the release (round 1, note 1).
- Handoff: the agents guide (a run's tools in use: the secrets on the nodes, the door's names `<server>__<tool>`
  as Claude Code shows them, `mcp__door__…`, `RunEnd.mcp`), operations (each MCP server's secret on every node, the
  server reachable from the egress network, the door and agent images rebuilt together).

## Design review

Round 1 (`sandbox-mcp-run.design.1`, not yet): B1 the proposal's E2E bullet matches the design; B2 a server without a
secret and an unreachable server, given to `sandbox-door-mcp` while it builds; B3 the pinned Claude Code recorded
first. Notes taken: the older images in Breakage and the handoff; `ToolCalls`; a `.invalid` host with a secret;
`IN_BYTES` covers every key.
