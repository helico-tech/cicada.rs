# Docs handoff for sandbox-door

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-sandbox` gets the command `cicada-sandbox door`, the LLM half of a run's door (ADR 0097, part 7), and the
public module `door`: `DoorFile` with `Price`, `DOOR_FILE` and `MAX_BODY` (always built, as the node will write the
file), and behind the new default feature `door` the server, `Door::open(input)` and `door::serve(door, listener,
shutdown)`. No run starts the door yet: `sandbox-door-llm` runs it in a run, with its network, image and secret; what
it costs (usage, budget, `/out/usage.json`) is `sandbox-door-budget`. Nothing breaks: `cicada-agents` keeps
`default-features = false` and builds neither the door nor an HTTP stack through it. Proven by
`crates/cicada-sandbox/tests/door.rs` (33 tests: in-process before a fake upstream, and the binary for its start and
stop) and the doc example of `src/door/mod.rs`. No guarantee row changes. No guide has a user for the door yet; items 3
and 4 are for the agents guide once `sandbox-door-llm` lands.

## 1. The crate in the map

**Where.** `AGENTS.md`, `Map`, the row of `crates/cicada-sandbox`.
**Text.** After `mcp (…)`: `door` (`cicada-sandbox door`, the LLM half of the run's door: `DoorFile` and `Price`,
`/in/door.json`; behind the default feature `door`, `Door` and `serve`, with `rules`, what passes, and `server`);
and after `tests/runner.rs`: `tests/door.rs`, the door before a fake upstream and as a binary.
**Caveats.** None.

## 2. The crate in the architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` paragraph.
**Text.** Add: the binary's third command, `door`, runs in the door container (not yet started by a run). It reads
`/in/door.json` and the real key from a file beside it, answers `GET /ready`, and serves the Anthropic messages and
token-counting endpoints behind the run token: it swaps in the key, lets through only what the config and its own
lists allow, and passes the answer through as it streams. Its HTTP server and client are behind the default feature
`door`; the node's crate builds the config type only.
**Caveats.** The budget and the usage are not counted yet (`sandbox-door-budget`).

## 3. What passes the door, for the agents guide

**Where.** `docs/guide/agents.md`, a new section on the door, when `sandbox-door-llm` gives it a user.
**Text.**

- Endpoints: `POST /v1/messages` and `POST /v1/messages/count_tokens`, with no query or `?beta=true` (sent on). Any
  other path or method is 404; every request but `GET /ready` needs the run token first (401).
- The token: as `x-api-key` or `Authorization: Bearer`; every credential header present must carry it. The upstream
  gets the real key as `x-api-key` and never the token.
- Headers sent on: `accept`, `anthropic-version` (only `2023-06-01`; another one, on any line, or none is 403),
  `user-agent`, `x-app`, and one `anthropic-beta` with the betas read from every line, each of them in the config's
  `betas` (else 403). `content-type` is always `application/json`, as the door encodes the body itself. No other
  header; no redirect is followed, and no proxy of the environment (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`) is used.
- The body: at most 32 MiB (413 `request_too_large`), a JSON object (else 400 `invalid_request_error`). Then 403
  `permission_error`, naming the rule, for:
  - a top-level field other than `model`, `messages`, `system`, `max_tokens`, `metadata`, `stop_sequences`, `stream`,
    `temperature`, `top_k`, `top_p`, `tools`, `tool_choice`, `thinking`, `context_management` and `output_config`
    (so `thread`, `fallbacks`, `mcp_servers` and `container` are refused);
  - a `model` that has no price in the config;
  - a `context_management` edit whose type does not start with `clear_` (a compaction edit);
  - a tool whose `type` is neither absent, `custom`, nor starts with a prefix of `serverTools`;
  - a message key other than `role` and `content`, a role other than `user`, `assistant` and `system`;
  - a content block, at any depth of `system`, a message's `content`, a `tool_result`'s `content`, a `document`'s
    `content` source and a `search_result`'s `content`, whose type is not `text`, `image`, `document`,
    `search_result`, `tool_use`, `tool_result`, `thinking`, `redacted_thinking` or `tool_reference`, or that has a key
    its type does not allow (so every server tool's block, `server_tool_use` and `web_fetch_tool_result` among them,
    and `container_upload`, are refused, even when `serverTools` names the tool);
  - an `image`'s or `document`'s source of a type other than `base64`, `text` or `content` (a `url` or `file` source),
    or with a key outside its type's (so a `file_id`).
  A tool's schema and a `tool_use`'s `input` may hold any field.
- The body sent on is the one checked, encoded again: a key given twice reaches the upstream once, with the value
  checked.
- The answer: status and body as the upstream sent them, streamed as they come, with only `content-type`,
  `request-id`, `retry-after` and `x-should-retry`. An upstream not reached, or failing before its headers, is 502
  `api_error`, which Claude Code retries. Connect timeout 10 seconds, no limit on an answer.
- `door.json`, format 1: `token`, `upstream` (`https`, or `http` to a loopback address; a path in it is kept),
  `keyFile` (relative, below `/in`; its trailing whitespace trimmed), `serverTools` and `betas` (none by default),
  `prices` per model with `input`, `output`, `cacheWrite5m`, `cacheWrite1h`, `cacheRead` (USD per million tokens),
  `serverToolRequest` (USD per request) and `contextTokens`. An unknown field, no model, a negative rate, a missing
  `contextTokens` or one of 0, an empty token or key, an empty server-tool prefix, an empty beta or one with a comma
  or a space, a `keyFile` outside `/in`, a bad URL or a port in use exit 2 before it listens, the cause on stderr.
- One log line per request on stderr (none for `GET /ready`): method, path, model, status; never a body, the token or the key. A model
  without a price is logged escaped and cut to 64 characters, so a request cannot write lines into the log.

**Caveats.** The lists of block keys come from the API reference with the betas the pinned Claude Code sends, answer
keys included; `sandbox-door-llm` checks them against a run with the real API, and a key that is new fails with its
name. The upstream's certificates are checked against the platform's roots, so the door's image needs CA
certificates (`sandbox-door-llm`).

## 4. The default features of cicada-sandbox, for the upgrade guide

**Where.** `docs/how-to/upgrading.md`, the section of 0.36.3.
**Text.** `cicada-sandbox` has a second default feature, `door` (`axum`, `reqwest` on rustls with `aws-lc-rs`, whose
musl build compiles `aws-lc-sys`). A host that depends on `cicada-sandbox` with `default-features = false`, as
`cicada-agents` does, builds neither; one that wants the binary without the door turns on `cli` alone.
**Caveats.** None.

## Blocking

None.

## Status

Proposed text only; no protected file changed, no prose written yet. Checks run, all passing, by round:

- Build (head 7435e4ad, on main c4e4c235, before code review 1): `cargo fmt --all --check`; `cargo clippy
  --workspace --all-targets -- -D warnings`; `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D
  warnings`; `cargo test -p cicada-sandbox --all-features` (door 31, runner 41, the rest 72); `cargo test -p
  cicada-agents`; `cargo test --workspace` (5,180 passed, PostgreSQL tests skipped); `scripts/ci/feature-builds.sh`;
  `scripts/ci/dependency-trees.sh`; `cargo test -p cicada-examples --test docs`; `openspec validate sandbox-door
  --strict`; `docker build --target sandbox -f images/agent/Dockerfile .` (aws-lc-sys builds on musl with the
  Dockerfile unchanged; the image's binary has `door`).
- Code review 1's fixes (head dcaa4c2b, on main e14c5bb8): `cargo fmt --all --check`; `cargo clippy -p
  cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox --all-features` (door
  33, runner 41, the rest 72); `cargo test -p cicada-examples --test docs` (11).
- Code review 2's notes, rebased on main 1fd77ea9 (the head that holds this text): `cargo fmt --all --check`; `cargo
  clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox
  --all-features` (door 33, runner 41, the rest 72); `cargo test -p cicada-examples --test docs` (11); `openspec
  validate sandbox-door --strict`. The workspace run and the docker build were not repeated: the code of
  `cicada-sandbox` is unchanged since code review 1, and main moved only in other crates and `openspec/`.
