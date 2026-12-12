# Design

`cicada-sandbox door`, the LLM half of the door (ADR 0097, part 7), as a program on its own. `sandbox-door-llm` starts
it in a run. The lists below were checked against what the pinned Claude Code really sends (`recording.md`, the
owner's pick D1: B). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Its files.** `cicada-sandbox door [--in /in] [--out /out] [--listen 0.0.0.0:8080]` reads `/in/door.json`
   (`DoorFile`, `format: 1`, unknown fields refused): the run `token`; the `upstream` URL (`https`, or `http` only to a
   loopback address, for tests; a path in it is kept, and the request's path is appended to it without a doubled `/`)
   and the `keyFile` under `/in` (its trailing whitespace trimmed; round 5, note 5); the `serverTools` (type
   prefixes such as `web_search`) it allows, none by default; the `budget` in USD and the `prices` per model (USD per
   million input, output, 5-minute cache-write, 1-hour cache-write and cache-read tokens, and per server-tool request,
   and its `contextTokens`), whose keys are the models it lets through, as a model needs a price (round 4: no
   separate `models` list); the `betas` it lets through.
   Bad input (a missing or unreadable file, an unknown field, a bad URL, no price at all) exits 2 before it listens,
   with the cause on stderr; so does a port it cannot bind and an `/out` it cannot write: the door writes an empty
   `usage.json` before it answers `/ready` (round 4, note 1). The
   types `DoorFile` and `DoorUsage` are always built, as `sandbox-door-llm` writes and reads them; the server is behind
   a new default feature `door` (`axum` and `reqwest` with rustls, both in the workspace), so a host that turns the
   default features off builds no HTTP stack.

2. **Ready.** `GET /ready` answers 204, with no token, once the config and the key are read. `sandbox-door-llm`'s
   runner waits for it before the agent starts.

3. **The token and the key.** A request carries the run token as `x-api-key` or `Authorization: Bearer`, compared in
   constant time; else 401. The door removes both and every request header but `content-type`, `accept`,
   `anthropic-version`, `anthropic-beta`, `user-agent` and `x-app` (the last two name the client honestly; the
   recording shows Claude Code sends them), and sets `x-api-key` to the real key. `anthropic-beta` keeps only the
   names in the config's `betas` and refuses any other, as a beta can open a new shape of the body (round 2 B1): the
   door reads every `anthropic-beta` header line, and sends one header built from the names it checked.
   `anthropic-version` must be `2023-06-01`, the one the recording shows (round 7, note 1). None
   by default: the catalog of `sandbox-door-llm` lists the ten the pinned Claude Code sends (`recording.md`), and
   refreshes them with each bump of the image. Its client follows no redirect
   (`Policy::none()`), so the key goes to the upstream's host only. The key is never logged nor in a response the door
   makes; upstream answers pass through as they are.

4. **What passes**, the same for both endpoints (403 `permission_error` otherwise, naming the rule; review B1, B2, B4):
   - `POST /v1/messages` and `POST /v1/messages/count_tokens`, with no query or `beta=true`; every other path 404;
   - a body of at most 32 MiB of JSON whose `model` has a price;
   - only the top-level fields `model`, `messages`, `system`, `max_tokens`, `metadata`, `stop_sequences`, `stream`,
     `temperature`, `top_k`, `top_p`, `tools`, `tool_choice`, `thinking`, `context_management` and `output_config`:
     `thread`, `fallbacks`, `speed`, `inference_geo`, `service_tier`, `container`, `mcp_servers` and any field the
     list does not name are refused. The builder checks the list against the API reference and what the pinned Claude
     Code sends (`agent-image`), and a later Claude Code that sends a new field fails with its name;
   - a message holds only the keys `role` and `content`, and `role` is `user`, `assistant` or `system` (the
     recording's); any other key is refused by name, as a top-level field is, since a beta the door lets through
     (`per-turn-control-…`, `mid-conversation-tool-changes-…`) can add a per-message field that brings a tool or a
     source (round 7, B2);
   - tools in `tools`: with no `type` or `type: "custom"`; another type only when it starts with a prefix in
     `serverTools`;
   - content blocks, deny by default (round 2 B1, B3): the door walks the block lists of `system`, of each message's
     `content`, and every block list inside a block it checks: a `tool_result`'s `content`, a `document` source's
     `content`, a `search_result`'s `content`, with the same rules at every depth (round 3, B1). It walks nothing else,
     so a schema or a tool call's `input` holding a field named `source` passes. A block's `type` is one of `text`,
     `image`, `document`, `search_result`, `tool_use`, `tool_result`, `thinking`, `redacted_thinking` and
     `tool_reference` (`ToolSearch` returns it whenever it loads a deferred tool, such as `submit_result`: refusing it
     would fail every run with a schema; the door does not check that it names a tool in `tools`, as a tool may leave
     `tools` mid-conversation). A `server_tool_use` block and a
     server tool's result block (`web_search_tool_result`, `web_fetch_tool_result` and the like) are refused in a
     request, whatever `serverTools` lists: a result the agent sends back could hold a `document` whose `source` is a
     `url` or a `file_id`, and the API would read it (round 6, B1). `serverTools` lets only the tool's entry in `tools`
     through; the API runs the tool and returns its results in the same response. In the recording WebSearch is a side
     request of its own whose results never come back in a request; a client that sends them back fails with the
     rule's name (decided in the loop, round 6; not taken: walking those blocks by their own shapes, rounds 3 to 5
     found each reading of them wrong). Any other type (`tool_addition`, `container_upload`, a
     `compaction` block and any new one) is refused. An `image` or `document` has a `source` of type `base64`, `text`
     or `content`, and no block and no block's `source` has a key `file_id`: a URL or a file makes the API fetch
     from outside or read the organisation's files. A `tool_use`'s `input` is not a block, so a `file_id` in it passes
     (round 5, note 2).

   The door forwards the body it checked, encoded again from what it parsed, not the bytes it got, so a key that
   occurs twice cannot pass the checks with one value and reach the upstream with another (review B5).

5. **Usage** (review B3). The response streams through as it comes; on the side the door reads it. A stream is
   complete when its `message_stop` arrives, a JSON body when it is read whole (up to 32 MiB). For a complete stream
   each counter is the last value seen in `message_start` or any `message_delta`; for JSON, the body's `usage`. When
   `usage.iterations` is present its entries are summed instead (compaction and the like bill there), with the
   top-level server-tool counts, which the entries do not carry; a cache write the usage does not split is priced at
   the 1-hour rate. Counted per model: input, output, 5-minute and 1-hour cache-write (`cache_creation`), cache-read
   tokens and server-tool requests; the cost in whole nano-dollars by `prices`. The cost is an estimate for the
   budget: the catalog gives the highest price tier of a model (long context included), so it is not lower than the
   bill. Only two failures cost nothing: an upstream the door could not connect to (nothing was sent), and an answer
   with a status that is not 2xx (round 5, B1). Token counting costs nothing either. Every other failure counts as a
   response that does not complete, below: a reset or a time-out after the request went out, before or after the
   answer's headers, as an answer that is not streamed sends its headers only after the whole billed answer. An SSE
   `error` event before `message_start` is an error answer in another form and costs nothing: no message was begun,
   and the agent cannot cause one, while a cut after `message_start` stays a cut (round 6, Q1, decided in the loop).
   Not taken: refusing `/v1/messages` without `stream: true`, which drops
   the JSON path, as Claude Code may fall back to a request that is not streamed (Q1 of round 5, decided in the
   loop).

   When the client goes away, the door keeps reading the upstream response to its end, so its usage is known (round 2
   B2). A response that does not complete (the upstream cuts it, sends an SSE `error` event after `message_start`, or
   it is under way at SIGTERM) counts its `max_tokens` as output and the last input counters it saw, in
   `message_start` or a later `message_delta` (round 6, note 1), or the model's context window (`contextTokens` in
   its price) priced at the 1-hour cache-write rate, the highest input rate, when none came (round 7, note 2) (round 3, B2; Q1 decided in the loop: an `error` event after `message_start` is
   a cut, as the tokens it billed are not known). A response is priced by the request's checked `model`, not the
   response's, which may be a dated id without a price (round 6, note 2).

6. **The budget.** A request is checked when it takes one of the places of decision 8, not when it arrives, so a
   request that waited for a place is refused if the budget was spent meanwhile (round 4, B1). It is refused with 403
   `permission_error` "the run's budget is spent", which Claude Code does not retry, once the cost so far reaches the
   budget: every finished response's cost, and for each response
   under way the input of its `message_start`. `budgetExceeded` turns true when the door refused a request for the
   budget, not when the cost merely reached it: a run whose last answer passed the budget and that then ended by
   itself did not lack budget (round 3, note 2). A response under way is never cut, so the requests in flight can pass
   the budget by their own output: one answer per request in flight, which is one for Claude Code's main loop and
   more while subagents run side by side. The agent holds the run token (ADR 0097 part 7), so its shell can send
   requests itself: the worst case is 8 requests that took their places before any `message_start`, each at
   `contextTokens` of input and its `max_tokens` of output, which the handoff states. Not taken: reserving each request's `max_tokens`
   (review Q1's first pick), as Claude Code asks for 128,000 on every request (`recording.md`): each reservation was a
   full answer of the model, and a budget refused its last few dollars.

7. **`/out/usage.json`** (`DoorUsage`, `format: 1`): the requests, the refusals per rule, the usage per model, the
   cost and `budgetExceeded`, written after each response and at the end (a temporary file, then a rename). On
   SIGTERM the door stops accepting, waits up to 5 seconds for the requests under way, writes it and exits 0. A write
   that fails after start is logged on stderr and the door goes on serving, the next write trying again; a final write
   that fails at SIGTERM exits 1 (round 7, note 3).

8. **Bounds.** At most 8 requests at once (more wait for a place; Q1 of round 4, decided in the loop: a cap that
   bounds the overshoot, while Claude Code's own requests rarely overlap more and only wait); the upstream's connect timeout 10 seconds and none on a
   response, as a stream may be long (the run's time limit ends it); a log line per request on stderr: method, path,
   model, status, tokens, never a body. An upstream the door cannot reach or that fails before its answer's headers
   (connect, TLS, a reset) gives 502 with an `api_error` body, which Claude Code retries (round 3, B3); what it costs
   is decision 5's. The upstream client keeps TCP keep-alive on (30 seconds), so an idle connection under a long
   answer that is not streamed is not dropped on the way out (round 5, B1).

## Tests

In-process: `door::serve` on a loopback port before a fake upstream (`axum`) that records what it gets. A request
shaped as `recording.md` describes (its headers, betas, fields, `role: "system"` messages, `tool_reference` blocks)
passes whole. A refused path,
token, model, tool type, top-level field (`thread`, `fallbacks`, `mcp_servers`), `url` and `file` sources, a
`file_id` and a `container_upload`, on both endpoints; an image with a `url` source inside a `document` source's
`content` and inside a `search_result`; a `server_tool_use` and its result refused even with their prefix listed (round
7, B1); a message with a key other than `role` and `content`, and two `anthropic-beta` lines, one of them unlisted; a
body over 32 MiB and one that is not JSON; a
duplicate `model` key forwarded as checked; the key swapped,
the token never sent on, a redirect not followed; a stream passed through in pieces with its usage counted, input
grown in its last `message_delta`, `iterations` summed, both cache-write prices; a stream cut before its end counted
at `max_tokens` and its `message_start`'s input; an SSE `error` event after `message_start` counted as a cut, and one before it at nothing; a `server_tool_use` and a
`web_fetch_tool_result` holding a `file_id` refused with `web_fetch` listed; a reset after the request went out counted as a
cut, with and without `stream`; a 529 answer counted at nothing; a `file_id` in a `tool_use`'s `input` passing, one in
a block's `source` refused; a response under way counted
at its input; the budget spent and the next request refused, while one under way ends whole; `budgetExceeded` only
after a refusal; an upstream that refuses connections answering 502 at no cost; the usage file; `GET /ready`; a config
with an unknown field, an `/out` that cannot be written and a port in use exiting 2 before listening; SIGTERM
writing the file and exiting 0; the usage of a response that is not streamed; a request waiting for a place refused
once the budget is spent; a cut whose `message_delta` raised the input counted at the raised input. The builder builds the image's `sandbox` target once (`docker build --target sandbox images/agent`), as the
default feature brings `aws-lc-sys` into its musl build (round 3, note 3).

## Breakage

- Nothing breaks. `cicada-sandbox` gains the default feature `door` (the upgrade guide, which says `cli` is its
  default, gains `door` beside it with `axum`, `reqwest` and `aws-lc-sys`; round 7, note 5); `cicada-agents` keeps `default-features = false`,
  `scripts/ci/feature-builds.sh` builds `cicada-sandbox` with no features, with `cli` alone and with `door` alone
  (round 6, note 4), and `scripts/ci/dependency-trees.sh` gains a check that `cicada-agents`' tree holds no `axum`, `hyper` or `reqwest`
  through `cicada-sandbox` (round 4, note 3).
- Handoff: the door's rules (what passes, the budget's overshoot and its worst case of decision 6, a cut response
  counted at `max_tokens`, each mid-stream `overloaded_error` a cut that Claude Code may retry, the usage file; with
  server tools, one response can bill several context windows through `usage.iterations` while `message_start` shows
  the first, so the worst case of decision 6 is larger; round 5, note 1) for the agents guide; the `cicada-sandbox`
  row of `docs/architecture.md`, which says there is no door yet, and of the `AGENTS.md` map, which gains the module
  `door` (round 5, note 4).

## Design review

Round 7 (`sandbox-door.design.7`, not yet): B1 a test line left from round 4 now says server-tool blocks are refused
even with their prefix listed; B2 a message's keys allowed by name. Notes taken: every `anthropic-beta` line and a
pinned `anthropic-version`, the context window at the 1-hour cache-write rate, the bad bodies' tests, a failed write
of `usage.json`, the upgrade guide's features. Note 4 (size): checked when the tasks are written.

Round 6 (`sandbox-door.design.6`, not yet): B1 a server tool's result block passed whole could carry a `file_id`;
server-tool blocks are now refused in a request. Notes taken: a cut's last input, the request's model prices it, the
spec's SHALL text, three feature builds; the door's listen address goes to `sandbox-door-llm`. Q1 decided in the loop:
an SSE `error` before `message_start` costs nothing.

Round 5 (`sandbox-door.design.5`, not yet): B1 only a failed connect and a non-2xx answer are free, every other
failure a cut, TCP keep-alive; B2 the spec's bad config. Notes taken: server tools in the worst case, `file_id` as a
key of a block or its source, `sandbox-door-mcp`'s line, the `AGENTS.md` row, the upstream's path and the key's
trailing whitespace. Q1 decided in the loop: the cut rule, not a refusal of requests that are not streamed.

Round 4 (`sandbox-door.design.4`, not yet): B1 the budget checked when a request takes its place, 8 places (Q1,
decided in the loop), the worst case stated; B2 server-tool blocks passed whole. Notes taken: `/out` and the port
checked before `/ready`, a JSON response's usage tested, `tool_reference` not checked against `tools`, a dependency
check, `models` dropped for the keys of `prices`, `overloaded_error` in the handoff.

Round 3 (`sandbox-door.design.3`, not yet): B1 block lists walked at every depth; B2 a response is complete at its
`message_stop`, a cut counted at `max_tokens` and its input; B3 bad config, SIGTERM and an unreachable upstream (502)
with tests. Notes taken: server-tool blocks named by prefix, `budgetExceeded` after a refusal and the overshoot per
request in flight, the image's musl build, the architecture row. Q1 decided in the loop: an SSE `error` event is a
cut. Note 4 (plain HTTP only to loopback, so `sandbox-door-llm`'s Docker test needs a way to a fake upstream) is a
finding of `sandbox-door-llm`.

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
