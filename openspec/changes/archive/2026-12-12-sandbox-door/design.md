# Design

`cicada-sandbox door`, the LLM half of the door (ADR 0097, part 7), as a program on its own: what passes it. What it
costs (the usage, the budget, the places, `usage.json`) is `sandbox-door-budget`, split off after design review 8;
`sandbox-door-llm` starts it in a run. The lists below were checked against what the pinned Claude Code really sends
(`recording.md`, the owner's pick D1: B). Version: the batch's unreleased version; nothing breaks.

## Decisions

1. **Its files.** `cicada-sandbox door [--in /in] [--out /out] [--listen 0.0.0.0:8080]` reads `/in/door.json`
   (`DoorFile`, `format: 1`, unknown fields refused): the run `token`; the `upstream` URL (`https`, or `http` only to a
   loopback address, for tests; a path in it is kept and the request's path appended without a doubled `/`); the
   `keyFile` under `/in`, its trailing whitespace trimmed; the `serverTools` (type prefixes such as `web_search`), none
   by default; the `betas`, none by default; the `prices` per model (USD per million input, output, 5-minute
   cache-write, 1-hour cache-write and cache-read tokens, per server-tool request, and its `contextTokens`), whose keys
   are the models it lets through; `sandbox-door-budget` prices with them and adds its `budget`. Bad input (a
   missing or unreadable file, an unknown field, a bad URL, no model, a price without `contextTokens` or with a
   negative number, an empty token or key) or a port it cannot bind exits 2 before it listens, with the cause on stderr. `DoorFile` is
   always built, as `sandbox-door-llm` writes it; the server is behind a new default feature `door` (`axum` and
   `reqwest` with rustls, both in the workspace), so a host that turns the default features off builds no HTTP stack.

2. **Ready and stop.** `GET /ready` answers 204, with no token, once it listens; `sandbox-door-llm`'s runner waits for
   it. On SIGTERM it stops accepting, waits up to 5 seconds for the requests under way and exits 0.

3. **The token, the key and the headers.** A request carries the run token as `x-api-key` or `Authorization: Bearer`,
   compared in constant time; else 401. The door forwards only `accept`, `anthropic-version` (which must be
   `2023-06-01`, the recording's), `anthropic-beta`, `user-agent` and `x-app` (the client's honest names), sets
   `content-type: application/json` itself, for the body it encoded (code review 1, note 3), and sets `x-api-key` to
   the real key. It reads every `anthropic-beta` line, refuses a name not in `betas` (a beta can open a new shape of
   the body), and sends one header of the names it checked; the catalog of `sandbox-door-llm` lists the ten the pinned
   Claude Code sends. Its client follows no redirect and uses no proxy of the environment (code review 1, note 1), so
   the key goes to the upstream's host only; the key is never logged nor in an answer the door makes.

4. **What passes**, the same for both endpoints. The checks run in this order (round 9, note 3): the token (401 on
   any path but `/ready`), the path (404), the body (413 `request_too_large` over 32 MiB, as the API answers; 400
   `invalid_request_error` when it is not JSON), then the rules below (403 `permission_error`, naming the rule):
   - `POST /v1/messages` and `POST /v1/messages/count_tokens`, with no query or `beta=true`, which is sent on as it
     came (round 9, note 2);
   - a JSON body of at most 32 MiB (axum's own limit raised to it) whose `model` has a price;
   - the top-level fields `model`, `messages`, `system`, `max_tokens`, `metadata`, `stop_sequences`, `stream`,
     `temperature`, `top_k`, `top_p`, `tools`, `tool_choice`, `thinking`, `context_management` and `output_config`
     only (`thread`, `fallbacks`, `mcp_servers` and any other refused by name); an edit in `context_management` has a
     type starting with `clear_` (the recording's `clear_thinking_20251015`), so a compaction edit, which bills
     through `usage.iterations` past what `sandbox-door-budget` can count for a cut, is refused (its round 2);
   - a message holds only `role` (`user`, `assistant` or `system`) and `content`, as a beta the door lets through can
     add a per-message field that brings a tool or a source;
   - a tool with no `type` or `type: "custom"`, or a type starting with a prefix in `serverTools`; the API runs such a
     tool and answers its results in the same response;
   - content blocks, deny by default: the door walks the block lists of `system`, of each message's `content`, and of
     a `tool_result`'s, a `document` source's and a `search_result`'s `content`, at every depth, and nothing else (a
     tool's schema or a `tool_use`'s `input` may hold any field). A block's type is one of `text`, `image`, `document`,
     `search_result`, `tool_use`, `tool_result`, `thinking`, `redacted_thinking` and `tool_reference` (which
     `ToolSearch` returns for a deferred tool such as `submit_result`; not checked against `tools`, as a tool may leave
     them mid-conversation), and its keys are those its type allows (round 8, Q1, decided in the loop: a beta can add a
     key as it can a field; the builder takes each type's keys from the API reference with the listed betas, the keys
     the API puts in its own answers included, as Claude Code sends the assistant's blocks back as it got them (such
     as `citations` on `text`, `caller` on `tool_use`); `recording.md` shows only what a fake upstream answered (round
     9, note 1), and `sandbox-door-llm` checks the list against a run with the real API; a new key fails with its
     name). A `server_tool_use` and a server tool's result block are refused whatever `serverTools`
     lists, as a result sent back can hold a `document` with a `url` or a `file_id` (round 6). An `image` or
     `document` has a `source` of type `base64`, `text` or `content`, and no block nor its `source` has a `file_id`.

   The door forwards the body it checked, encoded again from what it parsed, so a key that occurs twice cannot pass
   the checks with one value and reach the upstream with another.

5. **Passing the answer.** The answer streams through as it comes, status and body as the upstream sent them, with
   the headers `content-type`, `request-id`, `retry-after` and `x-should-retry` only: the SDK reads a body by its
   `content-type`, and Claude Code's retries by the last two; hop-by-hop headers and `content-length` are not sent on,
   as the door frames the body itself (round 9, B1). An
   upstream the door cannot reach, or that fails before its answer's headers, gives 502 with an `api_error` body,
   which Claude Code retries. The connect timeout is 10 seconds, none on an answer (the run's time limit ends it), and
   TCP keep-alive is on (30 seconds). A log line per request on stderr: method, path, model, status, never a body.

## Tests

In-process: `door::serve` on a loopback port before a fake upstream (`axum`) that records what it gets. A request
shaped as `recording.md` describes passes whole. Refused, on both endpoints: a path, a token, a model, a tool type, a
top-level field (`thread`, `fallbacks`, `mcp_servers`), a message key and a role, a block type and a block key, `url`
and `file` sources, a `file_id` in a block or its `source`, a `container_upload`, an image with a `url` inside a
`document` source's and a `search_result`'s `content`, a `server_tool_use` and a `web_fetch_tool_result` with
`web_fetch` listed, a compaction edit in `context_management`, an unlisted beta on a second header line, another `anthropic-version`; a body over 32 MiB (413)
and one that is not JSON (400); `/v1/files` without a token (401) and with one (404). A JSON answer keeps its
`content-type`, `retry-after` and `x-should-retry`, and loses another header; `?beta=true` reaches the upstream. Passing: a 3 MiB body, a `file_id` in a `tool_use`'s `input`, a schema property `source`. A
duplicate `model` forwarded as checked; the key swapped and the token never sent on; a redirect not followed; a stream
passed in pieces; an unreachable upstream answering 502; `GET /ready`; bad configs and a port in use exiting 2; SIGTERM
exiting 0. The builder builds the image's `sandbox` target once (`docker build --target sandbox -f
images/agent/Dockerfile .`), as `door` brings `aws-lc-sys` into its musl build.

## Breakage

- Nothing breaks. `cicada-sandbox` gains the default feature `door`; `cicada-agents` keeps `default-features = false`.
  `scripts/ci/feature-builds.sh` builds `cicada-sandbox` with no features, `cli` alone and `door` alone, and
  `scripts/ci/dependency-trees.sh` checks that `cicada-agents` has no `reqwest`, and no path to `axum` or `hyper`
  through `cicada-sandbox` (`cargo tree -i`, as it has `axum` directly for the transcript's router).
- Handoff: what passes, for the agents guide; the upgrade guide's default features of `cicada-sandbox` (`cli` and
  `door`, with `axum`, `reqwest` and `aws-lc-sys`); the `cicada-sandbox` rows of `docs/architecture.md` (no door yet)
  and of the `AGENTS.md` map (the module `door`).

## Design review

Round 9 (`sandbox-door.design.9`, not yet, the first after the split): B1 the answer's headers named. Notes taken:
block keys from the API reference with the answers' own keys, `?beta=true` sent on, the order of the checks and their
statuses, the config's wording, the MCP line of the proposals. Q1 (one run against the real API before the catalog is
final) is a finding of `sandbox-door-llm`. No round 10: the fixes are each a line and a test.

Eight rounds before, `sandbox-door.design.1` to `.8`, all "not yet"; the full record of rounds 1 to 7 is kept in the
reviews. They gave: an allow-list of top-level fields, of message keys and of block types, walked at every depth;
`file_id` and `url` sources refused; server-tool blocks refused in a request (round 6, D2, decided in the loop and put
to the owner); the checked body forwarded; betas from the config and every header line read; `tool_reference` and the
headers from the recording (D1: B). Round 8 asked for the split (note 1) and for block keys (Q1, decided in the loop:
yes); its B1 and its notes on cost are `sandbox-door-budget`'s.
