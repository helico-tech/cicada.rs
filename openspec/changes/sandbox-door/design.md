# Design

`cicada-sandbox door`, the LLM half of the door (ADR 0097, part 7), as a program on its own. `sandbox-door-llm` starts
it in a run. Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Its files.** `cicada-sandbox door [--in /in] [--out /out] [--listen 0.0.0.0:8080]` reads `/in/door.json`
   (`DoorFile`, `format: 1`, unknown fields refused): the run `token`; the `upstream` URL (`https`, or `http` only to a
   loopback address, for tests) and the `keyFile` under `/in`; the `models` it lets through; the `serverTools` (type
   prefixes such as `web_search`) and `mcpServers` (bool) it allows, none by default; the `budget` in USD and the
   `prices` per model (USD per million input, output, cache-write and cache-read tokens, and per server-tool request).
   A model without a price is refused at start. Bad input exits 2 before it listens, with the cause on stderr. The
   types `DoorFile` and `DoorUsage` are always built, as `sandbox-door-llm` writes and reads them; the server is behind
   a new default feature `door` (`axum` and `reqwest` with rustls, both in the workspace), so a host that turns the
   default features off builds no HTTP stack.

2. **Ready.** `GET /ready` answers 204, with no token, once the config and the key are read. `sandbox-door-llm`'s
   runner waits for it before the agent starts.

3. **The token.** A request carries the run token as `x-api-key` or `Authorization: Bearer`, compared in constant
   time; else 401. The door removes both and every request header but `content-type`, `accept`, `anthropic-version`
   and `anthropic-beta`, and sets `x-api-key` to the real key. The key is never logged nor in a response the door
   makes; upstream answers pass through as they are.

4. **What passes** (403 `permission_error` otherwise, naming the rule):
   - `POST /v1/messages` and `POST /v1/messages/count_tokens`, with no query or `beta=true`; every other path 404;
   - a body of at most 32 MiB of JSON whose `model` is in `models`;
   - tools: with no `type` or `type: "custom"`; another type only when it starts with a prefix in `serverTools`;
   - no `mcp_servers` unless `mcpServers`, and no `container` (code execution's);
   - every content block anywhere in `system` and `messages` (tool results included) whose `source` has the `type`
     `base64`, `text` or `content`: `url` and `file` make the API fetch from outside or read the organisation's files.

   Unknown fields otherwise pass, so a newer Claude Code works; the rules close the ways out ADR 0097 names.

5. **Streaming and usage.** The response streams through as it comes. On the side the door reads it: for
   `text/event-stream`, the usage of `message_start` and the last of `message_delta`; for JSON, the `usage` of the
   whole body (read up to 32 MiB). It counts per model the input, output, cache-write and cache-read tokens and the
   server-tool requests, and the cost in whole nano-dollars by `prices`. Token counting costs nothing.

6. **The budget.** Before it forwards a request, a spent budget (cost ≥ budget) answers 403 `permission_error`
   "the run's budget is spent", which Claude Code does not retry; `budgetExceeded` turns true. A response under way
   is never cut, so the spend can pass the budget by the requests already sent.

7. **`/out/usage.json`** (`DoorUsage`, `format: 1`): the requests, the refusals per rule, the usage per model, the
   cost and `budgetExceeded`, written after each response and at the end (a temporary file, then a rename). On
   SIGTERM the door stops accepting, waits up to 5 seconds for the requests under way, writes it and exits 0.

8. **Bounds.** At most 64 requests at once (more wait); the upstream's connect timeout 10 seconds and none on a
   response, as a stream may be long (the run's time limit ends it); a log line per request on stderr: method, path,
   model, status, tokens, never a body.

## Tests

In-process: `door::serve` on a loopback port before a fake upstream (`axum`) that records what it gets. A refused path,
token, model, tool type, MCP server, `container` and `url` and `file` sources; the key swapped and the token never sent
on; a stream passed through in pieces with its usage counted; the budget spent and the next request refused; the
usage file; `GET /ready`.

## Breakage

- Nothing breaks. `cicada-sandbox` gains the default feature `door`; `cicada-agents` keeps `default-features = false`.
- Handoff: the door's rules (what passes, the budget's overshoot, the usage file) for the agents guide.
