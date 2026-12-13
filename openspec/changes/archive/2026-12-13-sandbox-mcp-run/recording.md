# The pinned Claude Code's MCP client against the door

Recorded on 2026-12-13 for design decision 1. Claude Code 2.1.346 (`claude --version`) in the agent image
(`images/agent/Dockerfile`, target `claude-code`), on an internal Docker network, so no request left the machine and
no real key was used. The raw records hold Claude Code's own system prompt and are not kept here.

## Method

One small Node server on the network alias `door`, port 8080, stood for the door. At `/mcp` it answered as the door
does (`crates/cicada-sandbox/src/door/tools.rs`): JSON only, no session id, `405` to any method but `POST`, `401`
without `Authorization: Bearer <token>`, `initialize` in the asked version when it is `2025-06-18` or `2025-03-26` and
else in `2025-06-18`, `202` to a notification, `-32601` to another method, and one tool, `echo__say`, as the door
lists `<server>__<tool>`. It logged each request's method, target, `Host`, whether it carried the run token as bearer
and whether a `Proxy-Authorization` came with it, the MCP method, the asked protocol version and the
`Mcp-Protocol-Version` header. At `/v1/messages` it logged the tool names of the request and answered a stream that
calls `mcp__door__echo__say` with `{"text": "hi"}`, then, after the tool result, the text `done`.

`claude -p "Say hi with the echo tool" --output-format stream-json --verbose --setting-sources user
--permission-mode bypassPermissions --mcp-config /cfg/mcp.json --strict-mcp-config` ran in the image as the runner
starts it: `CLAUDE_CONFIG_DIR` with the runner's `settings.json`; `ANTHROPIC_BASE_URL=http://door:8080`,
`ANTHROPIC_API_KEY` the run token; `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` all
`http://run:<token>@door:8080`; `NO_PROXY` and `no_proxy` both `localhost,127.0.0.1,::1,door`. `mcp.json` held the
runner's `cicada` (the image's `cicada-sandbox mcp`, stdio) and the new `door`:
`{"type": "http", "url": "http://door:8080/mcp", "headers": {"Authorization": "Bearer <token>"}}`.

| Run | The listener's `tools/list` | The first turn |
| --- | --- | --- |
| A | at once | answers `done` (before the script called the tool) |
| C | at once | calls `mcp__door__echo__say` |
| D | after 5 s | calls `mcp__door__echo__say` |

Each run exited 0 with the result `done`.

## Seen

In every run, before the first turn, in this order and all in origin form (`POST /mcp`, `Host: door:8080`), with
`Authorization: Bearer <token>` and without `Proxy-Authorization`:

1. `server/discover`, a method of a newer MCP version; the listener answered `-32601`, and Claude Code went on. The
   real door answers it otherwise, as the code review found running the door image against the pinned Claude Code:
   `400`, from its `MCP-Protocol-Version` check, before it reads the body. Claude Code falls back from that too: the
   door's log reads `POST /mcp 400`, `initialize 200`, `notifications/initialized 202`, `GET 405`, `tools/list 200`,
   and `door` connects.
2. `initialize` asking protocol version `2025-11-25`, `clientInfo` `claude-code` `2.1.346`, capabilities `roots` and
   `elicitation`, `Accept: application/json, text/event-stream`. Answered in `2025-06-18`, which Claude Code took: every
   later request carried `Mcp-Protocol-Version: 2025-06-18`.
3. `notifications/initialized`, answered `202`.
4. `GET /mcp`, for a stream of the server's own messages, answered `405`; Claude Code did not try again and went on.
5. `tools/list`.

The stream-json `init` event listed both servers `connected` and the tool `mcp__door__echo__say`. The tool is deferred
behind `ToolSearch`: the Messages API request's `tools` hold no `mcp__…` tool, and its body names it. In run D the
first `POST /v1/messages` came 5 s after the `tools/list` request, right after its answer: Claude Code waits for the
tool list before its first turn. In runs C and D the call went to `POST /mcp` as `tools/call` with `name` `echo__say`
and `{"text": "hi"}`, straight with the bearer, and the second turn's request held the tool result `said: hi`.

## Against the design

1. Claude Code reaches the door's `/mcp` straight, in origin form and with the run token as bearer, with the proxy
   variables set and the door's host in `NO_PROXY`: decision 4 holds as written.
2. It asks `2025-11-25` and takes the door's `2025-06-18`; it sends `server/discover` first and falls back from the
   door's `400` (the listener's `-32601` too); it opens `GET /mcp` and takes `405`. The pinned Claude Code connects to
   the door as it is. Its binary also has a path with no older version to fall back to, so a later Claude Code may not
   connect after the `400`: the door's answer to `server/discover` changes in a later change (`sandbox-app-tools-run`).
3. It waits for `tools/list` before the first turn, so a slow server delays the start up to the door's list time
   (30 s), and the tools are there from the first turn.
4. Claude Code names the door's tools `mcp__door__<server>__<tool>`.

To record again after a Claude Code bump, repeat runs C and D against the new image.
