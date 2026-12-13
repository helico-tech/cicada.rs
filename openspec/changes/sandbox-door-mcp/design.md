# Design

The door's MCP endpoint for remote servers (ADR 0097, part 7): the agent asks the door for the run's tools, and the
door calls each remote server with its credential, which the agent never sees. The catalog names the servers
(`sandbox-mcp-catalog`); the node and the runner wire them in `sandbox-mcp-run`; the app's own tools come in
`sandbox-app-tools`. Crate: `cicada-sandbox`, behind its feature `door`. Version: the unreleased one.

## Decisions

1. **The config.** `DoorFile.mcp: Vec<McpServer { name, url, credential_file, tools }>`, empty by default and not
   written when empty, so the file stays format 1: `url` by `upstream_base`'s rule, kept as written;
   `credential_file` an optional file relative to the input folder and below it, as `keyFile`, trimmed, sent as
   `Authorization: Bearer`; `tools` the names the run may call. The door refuses a bad entry when it starts (exit 2).

2. **The endpoint.** `POST /mcp`, MCP's streamable HTTP transport, answered as `application/json` only (the
   transport lets a server do so): `initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`;
   another method is JSON-RPC `-32601`. `GET /mcp` is `405`, as the door sends nothing unasked. No `Mcp-Session-Id`:
   the door serves one run. Behind the run token as `Authorization: Bearer` (Claude Code's HTTP server `headers`);
   without it `401`, counted as `mcpToken`. A body over 4 MiB is `413`.

3. **The tools.** The door names each tool `<server>__<tool>` in one list. On the first `tools/list` it asks each
   server for its own (`tools/list`, following `nextCursor` for at most 10 pages) and answers the run's tools with the
   server's own description, input schema and annotations, under the door's name; a tool the server does not offer is
   left out and logged once. Not taken: definitions in the catalog, which go stale when a server changes its tools.

4. **A call.** `tools/call` of a name not in the run's list is JSON-RPC `-32602`, counted as `mcpTool`. Otherwise the
   door sends the call to its server under the server's own name with the arguments as they came, and answers the
   server's result as it came, its JSON-RPC error too. Each server has one MCP session for the run, opened on first
   use (`initialize`, then `notifications/initialized`) and opened again once when the server answers `404` to its
   `Mcp-Session-Id`. A server's answer may be JSON or an SSE stream, read until the response with the call's id;
   its notifications are dropped. Bounds: 4 MiB per answer, 120 s per call and 30 s per `tools/list` page, else a
   tool error naming the cause (`isError: true`), not a refusal. Redirects are not followed, so the credential goes
   only to the catalog's URL. Not taken: a session per call, which repeats `initialize` and loses a server's state.

5. **The usage.** `DoorUsage.mcp`, written once the config has a server: `calls`, the count per `<server>/<tool>`,
   and `errors`, the calls that ended in a tool error of the door's own. Refusals by rule are in `refusals`. The LLM
   half keeps refusing `mcp_servers` in a message request: Claude Code reaches `/mcp` directly.

## Tests

In `cicada-sandbox`, with the door's `serve` and a fake MCP server on loopback (`http` to loopback, as the upstream's
rule allows): `initialize` and `tools/list` list only the run's tools under the door's names with the server's
schemas, across two pages; a call reaches the server under its own name with the credential and its answer comes
back; an SSE answer is read to its response; a tool outside the list is `-32602`; no token is `401`; a server that
answers `404` to its session is initialised again once; a slow server ends the call as a tool error after 120 s on
virtual time, a too-large answer too; a redirect is not followed; a bad `mcp` entry fails `DoorFile::parse`; a file
without `mcp` parses and writes as before; `usage.json` counts the calls. Docker comes with `sandbox-mcp-run`.

## Breakage

None for users: new fields with defaults (`DoorFile` and `DoorUsage` are `#[non_exhaustive]`). Handoff: the
`cicada-sandbox` row of `docs/architecture.md` (the door's MCP endpoint); the guides wait for `sandbox-mcp-run`.
