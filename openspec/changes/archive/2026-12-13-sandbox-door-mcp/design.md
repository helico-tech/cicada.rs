# Design

The door's MCP endpoint for remote servers (ADR 0097, part 7): the agent asks the door for the run's tools, and the
door calls each remote server with its credential, which the agent never sees. The catalog names the servers
(`sandbox-mcp-catalog`); the node and the runner wire them in `sandbox-mcp-run`; the app's own tools come in
`sandbox-app-tools`. Crate: `cicada-sandbox`, behind its feature `door`. Version: the unreleased one.

## Decisions

1. **The config.** `DoorFile.mcp: Vec<McpServer { name, url, credential_file, tools }>`, empty by default and not
   written when empty, so the file stays format 1. The door refuses at its start (exit 2): a name that is not 1 to 32
   lowercase letters, digits and `-` (no `_`, so the first `__` of a door name ends the server; round 1, B3), a name
   given twice, a `url` that breaks `upstream_base`'s rule (kept as written), a `credential_file` that is not relative
   to the input folder and below it, as `keyFile` (optional: without one the door sends no `Authorization`; its value
   trimmed, sent as `Authorization: Bearer`; `sandbox-mcp-run`'s design review 1), no tools, a
   tool name that is not 1 to 64 of `A-Z a-z 0-9 _ -`, and a tool given twice.

2. **The endpoint.** `POST /mcp`, MCP's streamable HTTP transport of protocol `2025-06-18` (and `2025-03-26`, which
   a client may ask in `initialize`), answered as `application/json` only, as the transport allows: `initialize`,
   `notifications/initialized`, `ping`, `tools/list`, `tools/call`; another method is JSON-RPC `-32601`. `GET /mcp`
   is `405`, as the door sends nothing unasked. No `Mcp-Session-Id`: the door serves one run; an
   `MCP-Protocol-Version` header is read and not required. Behind the run token as `Authorization: Bearer` only
   (Claude Code's HTTP server `headers`); without it `401`, counted as `mcpToken`. A body over 4 MiB is `413`, counted
   as `body` as on the LLM endpoints; `405` and `-32601` are counted nowhere but the log (round 1, note 4). The path
   rule of the LLM half becomes: any path but messages, token counting, `/ready` and `/mcp` is `404` (round 1, B2).

3. **The tools.** The door names each tool `<server>__<tool>` in one list. A `tools/list` asks every server whose list
   it does not hold yet, all at once, under one limit of 30 s, following `nextCursor` for at most 10 pages; it keeps
   each list it got for the run, and leaves out a server that failed (an error, a time-out, a redirect, an answer too
   large), logged once, to be asked again at the next `tools/list` (round 1, B1). The answer holds the run's tools
   with each server's own description, input schema and annotations, under the door's name; a tool the server does
   not offer is left out and logged once. Not taken: definitions in the catalog, which go stale when a server changes
   its tools; failing the whole list for one server, which costs the agent every door tool.

4. **A call.** `tools/call` of a name not in the run's list is JSON-RPC `-32602`, counted as `mcpTool`. Otherwise the
   door sends the call to its server under the server's own name with the arguments as they came, and answers the
   server's result as it came, its JSON-RPC error too. Each server has one MCP session for the run, opened on first
   use (`initialize`, then `notifications/initialized`). When the server answers `404` to its `Mcp-Session-Id`, the
   door opens a new session and sends that call again, once per call, as a `404` means the server ran nothing (round
   1, B4). A server's answer may be JSON or an SSE stream, read until the response with the call's id; its
   notifications are dropped. At most 8 calls run at once, more wait for a place, as the servers' credentials and
   their rate limits are shared by the app (round 1, note 1). Bounds: 4 MiB per answer and 120 s per call, else a
   tool error naming the cause (`isError: true`), not a refusal; a server the door cannot reach (its name does not
   resolve, the connection or TLS fails) is such a tool error too, counted in `errors` (`sandbox-mcp-run`'s design
   review 1). Redirects are not followed, so the credential goes
   only to the catalog's URL. After `SIGTERM` no call starts; one under way gets the door's 5 s grace (round 1, note
   2). Not taken: a session per call, which repeats `initialize` and loses a server's state.

5. **The usage.** `DoorUsage.mcp`, written once the config has a server: per `<server>/<tool>`, `calls` and `errors`
   (the calls that ended in a tool error of the door's own). Refusals by rule are in `refusals`. `sandbox-mcp-run`
   copies it into the run's end (round 1, note 3). The LLM half keeps refusing `mcp_servers` in a message request:
   Claude Code reaches `/mcp` directly.

## Tests

In `cicada-sandbox`, with the door's `serve` and fake MCP servers on loopback (`http` to loopback, as the upstream's
rule allows): `initialize` and `tools/list` list only the run's tools under the door's names with the servers' schemas,
across two pages; a server that fails its list is left out and asked again at the next `tools/list`, the others listed;
a call reaches the server under its own name with the credential and its answer comes back; an SSE answer is read to its
response; a tool outside the list is `-32602`; no token is `401`; a `404` to the session opens a new one and sends the
call again, once; a slow server ends the call as a tool error at the call's limit, a too-large answer too, and a server
that does not list within the list's limit is left out, both limits shortened through the hidden `Door::with_mcp_times`
and waited for in real time, as a paused clock also jumps to the time-outs of the connections a test opens, with a unit
test pinning the defaults of 30 and 120 s; a redirect is not followed; the ninth call waits for a place; each bad `mcp`
entry of decision 1 fails `DoorFile::parse`; a file without `mcp` parses and writes as before; `usage.json` counts calls
and errors per tool; `/mcp` is no longer `404`, another path still is.

## Breakage

None for users: new fields with defaults (`DoorFile` and `DoorUsage` are `#[non_exhaustive]`). Handoff: the
`cicada-sandbox` row of `docs/architecture.md` (the door's MCP endpoint); the guides wait for `sandbox-mcp-run`.

## Design review

Round 1 (`sandbox-door-mcp.design.1`, not yet): B1 the servers listed at once under 30 s, a failing one left out and
asked again; B2 the path rule modified for `/mcp`; B3 the start-up checks named, no `_` in server names (in
`sandbox-mcp-catalog` too); B4 a new session and the call sent again, once per call. Notes taken: 8 calls at once;
`SIGTERM`; the usage per tool, read into the end by `sandbox-mcp-run`; the protocol versions, the header, Bearer
only, the counted rules; the spec's scenarios.
