# Design

`cicada-sandbox door`, the LLM half of the door (ADR 0097, part 7), as a program on its own. `sandbox-door-llm` starts
it in a run. The lists below were checked against what the pinned Claude Code really sends (`recording.md`, the
owner's pick D1: B). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Its files.** `cicada-sandbox door [--in /in] [--out /out] [--listen 0.0.0.0:8080]` reads `/in/door.json`
   (`DoorFile`, `format: 1`, unknown fields refused): the run `token`; the `upstream` URL (`https`, or `http` only to a
   loopback address, for tests) and the `keyFile` under `/in`; the `models` it lets through; the `serverTools` (type
   prefixes such as `web_search`) it allows, none by default; the `budget` in USD and the `prices` per model (USD per
   million input, output, 5-minute cache-write, 1-hour cache-write and cache-read tokens, and per server-tool request,
   and its `contextTokens`); the `betas` it lets through.
   A model without a price is refused at start. Bad input exits 2 before it listens, with the cause on stderr. The
   types `DoorFile` and `DoorUsage` are always built, as `sandbox-door-llm` writes and reads them; the server is behind
   a new default feature `door` (`axum` and `reqwest` with rustls, both in the workspace), so a host that turns the
   default features off builds no HTTP stack.

2. **Ready.** `GET /ready` answers 204, with no token, once the config and the key are read. `sandbox-door-llm`'s
   runner waits for it before the agent starts.

3. **The token and the key.** A request carries the run token as `x-api-key` or `Authorization: Bearer`, compared in
   constant time; else 401. The door removes both and every request header but `content-type`, `accept`,
   `anthropic-version`, `anthropic-beta`, `user-agent` and `x-app` (the last two name the client honestly; the
   recording shows Claude Code sends them), and sets `x-api-key` to the real key. `anthropic-beta` keeps only the
   names in the config's `betas` and refuses any other, as a beta can open a new shape of the body (round 2 B1). None
   by default: the catalog of `sandbox-door-llm` lists the ten the pinned Claude Code sends (`recording.md`), and
   refreshes them with each bump of the image. Its client follows no redirect
   (`Policy::none()`), so the key goes to the upstream's host only. The key is never logged nor in a response the door
   makes; upstream answers pass through as they are.

4. **What passes**, the same for both endpoints (403 `permission_error` otherwise, naming the rule; review B1, B2, B4):
   - `POST /v1/messages` and `POST /v1/messages/count_tokens`, with no query or `beta=true`; every other path 404;
   - a body of at most 32 MiB of JSON whose `model` is in `models`;
   - only the top-level fields `model`, `messages`, `system`, `max_tokens`, `metadata`, `stop_sequences`, `stream`,
     `temperature`, `top_k`, `top_p`, `tools`, `tool_choice`, `thinking`, `context_management` and `output_config`:
     `thread`, `fallbacks`, `speed`, `inference_geo`, `service_tier`, `container`, `mcp_servers` and any field the
     list does not name are refused. The builder checks the list against the API reference and what the pinned Claude
     Code sends (`agent-image`), and a later Claude Code that sends a new field fails with its name;
   - tools in `tools`: with no `type` or `type: "custom"`; another type only when it starts with a prefix in
     `serverTools`;
   - content blocks, deny by default (round 2 B1, B3): the door walks the blocks of `system`, of each message's
     `content` and of each `tool_result`'s `content`, and nothing else, so a schema or a tool call's `input` holding a
     field named `source` passes. A block's `type` is one of `text`, `image`, `document`, `search_result`, `tool_use`,
     `tool_result`, `thinking`, `redacted_thinking` and `tool_reference` (it names a tool the request already
     carries, and `ToolSearch` returns it whenever it loads a deferred tool, such as `submit_result`: refusing it
     would fail every run with a schema), or a server tool's result whose tool `serverTools` allows;
     any other type (`tool_addition`, `container_upload`, a `compaction` block and any new one) is refused. An
     `image` or `document` has a `source` of type `base64`, `text` or `content`, and no block has a `file_id`: a URL
     or a file makes the API fetch from outside or read the organisation's files.

   The door forwards the body it checked, encoded again from what it parsed, not the bytes it got, so a key that
   occurs twice cannot pass the checks with one value and reach the upstream with another (review B5).

5. **Usage** (review B3). The response streams through as it comes; on the side the door reads it. For
   `text/event-stream` each counter is the last value seen in `message_start` or any `message_delta`; for JSON, the
   `usage` of the whole body (read up to 32 MiB). When `usage.iterations` is present its entries are summed instead
   (compaction and the like bill there), with the top-level server-tool counts, which the entries do not carry; a
   cache write the usage does not split is priced at the 1-hour rate. Counted per model: input, output, 5-minute and 1-hour cache-write
   (`cache_creation`), cache-read tokens and server-tool requests; the cost in whole nano-dollars by `prices`. A
   response that ends without its usage (the client or the upstream dropped it, or SIGTERM) counts its `max_tokens` as
   output. The cost is an estimate for the budget: the catalog gives the highest price tier of a model (long context
   included), so it is not lower than the bill. Token counting and an error answer cost nothing.

   When the client goes away, the door keeps reading the upstream response to its end, so its usage is known (round 2
   B2). Only a response the upstream cuts, or one under way at SIGTERM, has no usage: it counts the model's context
   window (`contextTokens` in its price) as input and its `max_tokens` as output.

6. **The budget.** A request is refused with 403 `permission_error` "the run's budget is spent", which Claude Code
   does not retry, once the cost so far reaches the budget: every finished response's cost, and for each response
   under way the input of its `message_start`. `budgetExceeded` then turns true. A response under way is never cut,
   so the requests in flight can pass the budget by their own output: about one answer, as Claude Code's turns run
   one at a time and only a subagent or a WebSearch overlaps. Not taken: reserving each request's `max_tokens`
   (review Q1's first pick), as Claude Code asks for 128,000 on every request (`recording.md`): each reservation was a
   full answer of the model, and a budget refused its last few dollars.

7. **`/out/usage.json`** (`DoorUsage`, `format: 1`): the requests, the refusals per rule, the usage per model, the
   cost and `budgetExceeded`, written after each response and at the end (a temporary file, then a rename). On
   SIGTERM the door stops accepting, waits up to 5 seconds for the requests under way, writes it and exits 0.

8. **Bounds.** At most 64 requests at once (more wait); the upstream's connect timeout 10 seconds and none on a
   response, as a stream may be long (the run's time limit ends it); a log line per request on stderr: method, path,
   model, status, tokens, never a body.

## Tests

In-process: `door::serve` on a loopback port before a fake upstream (`axum`) that records what it gets. A request
shaped as `recording.md` describes (its headers, betas, fields, `role: "system"` messages, `tool_reference` blocks)
passes whole. A refused path,
token, model, tool type, top-level field (`thread`, `fallbacks`, `mcp_servers`), `url` and `file` sources, a
`file_id` and a `container_upload`, on both endpoints; a duplicate `model` key forwarded as checked; the key swapped,
the token never sent on, a redirect not followed; a stream passed through in pieces with its usage counted, input
grown in its last `message_delta`, `iterations` summed, both cache-write prices; a stream cut before its end counted
at `max_tokens`; a response under way counted at its input; the budget spent and the next request refused, while one
under way ends whole; the usage file;
`GET /ready`.

## Breakage

- Nothing breaks. `cicada-sandbox` gains the default feature `door`; `cicada-agents` keeps `default-features = false`.
- Handoff: the door's rules (what passes, the budget's overshoot, the usage file) for the agents guide.

## Design review

After the recording (D1: B, `recording.md`): `tool_reference` allowed, `user-agent` and `x-app` kept, the catalog's
betas named, the budget without reservations of `max_tokens`.

Round 2 (`sandbox-door.design.2`, not yet): B1 betas listed in the config and content blocks denied by default;
B2 the door reads a response to its end when the client goes; B3 only content blocks walked. Notes taken: unsplit
cache writes at the 1-hour rate, the top-level server-tool counts, errors cost nothing.

Round 1 (`sandbox-door.design.1`, not yet): B1 an allow-list of top-level fields; B2 the whole body walked for sources,
`file_id` and `container_upload`, on both endpoints; B3 usage from the last counters, `iterations`, two cache-write
prices, an unfinished stream at `max_tokens`, prices as an upper bound; B4 no MCP servers in this change; B5 the
checked body forwarded. Notes taken: no redirects; web tools are an exit for `sandbox-door-llm`'s catalog. Q1 decided
in the loop: reservations of `max_tokens`.
