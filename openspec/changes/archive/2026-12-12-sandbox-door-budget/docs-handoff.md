# Docs handoff for sandbox-door-budget

Version: 0.36.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-sandbox door` now counts what each answer costs and keeps the run to its budget; it builds on `sandbox-door`
in the same unreleased version, so nothing breaks for a released user. Public items: `DoorFile.budget` (required,
USD), `DoorFile::new(token, upstream, key_file, budget)`, `door::PLACES` (8), `door::DoorUsage` and
`door::ModelUsage` with `door::USAGE_FILE` (`usage.json`), always built; behind the feature `door`,
`door::serve(door, listener, output, shutdown)`, which now takes the output folder and answers the final `DoorUsage`
or a `door::ServeError` (`Output`, `Server`, `FinalWrite`). The command's exit codes: 2 before it is ready (also for
an `--out` it cannot write), 0 after SIGTERM, 1 when the last `usage.json` cannot be written, 6 otherwise. Still no
run starts the door (`sandbox-door-container`). Proven by `crates/cicada-sandbox/tests/door.rs` (54 tests, 21 of them
new: in process before a fake upstream, and the binary for its start, stop and writes), the unit tests of
`door::usage` and `door::count`, and the doc example of `src/door/mod.rs`. No guarantee row changes.

This builds on the `sandbox-door` handoff (archived in `openspec/changes/archive/2026-12-12-sandbox-door/`): where that
one's items are not written yet, write them with the additions below.

## 1. The crate in the architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` row (with `sandbox-door`'s item 2).
**Text.** Add after the door's sentence: the door counts each answer's usage and cost by the config's prices and keeps
the run to its budget: at most 8 requests under way at once, a message request refused once the cost reaches the
budget, and the usage written to `/out/usage.json` (`DoorUsage`) before it is ready, after each counted answer and
refusal, and at its end. Each request's exchange with the upstream runs in a task of its own that holds the request's
place until its answer is read to its end and counted, so a client that hangs up neither escapes the count nor frees a
place.
**Caveats.** The cost is an upper bound of the bill only while the run may use no server tool.

## 2. The crate in the map

**Where.** `AGENTS.md`, `Map`, the row of `crates/cicada-sandbox` (with `sandbox-door`'s item 1).
**Text.** The module `door` holds also `usage` (`DoorUsage`, `ModelUsage`, the exact decimals and the rates) and,
behind the feature `door`, `count` (an answer's counters, the SSE events, the ledger of the run).
**Caveats.** None.

## 3. The budget, for the agents guide

**Where.** `docs/guide/agents.md`, the section on the door that `sandbox-door`'s item 3 starts, when
a run starts the door (`sandbox-door-container`, `sandbox-door-llm`).
**Text.**

- `door.json` gains the required `budget`, in USD, above 0, read exactly to the nano-dollar (at most 9 decimal
  places). Each `prices` rate is read exactly to the micro-dollar (at most 6 places). A missing, zero or negative
  budget, or a number with more places, exits 2 before it listens. Give each model its highest price tier.
- What is counted: each answer to `POST /v1/messages`, to its end, whether its client stays or not, by its last
  `usage` (each counter's last value in `message_start` and the `message_delta`s of a stream, or a JSON body's; with
  `usage.iterations`, the entries summed). Per model: input, output, 5-minute and 1-hour cache-write and cache-read
  tokens, and server-tool requests, priced by the request's `model`. A cache write the usage does not split is priced
  at the 1-hour rate. Each counter's cost is rounded up to whole nano-dollars. Sums saturate rather than wrap.
- An upper bound: while `serverTools` is empty, the cost is not lower than the bill. With server tools it is an
  estimate that can be low: a loop's `iterations` may run on another model and are priced at the request's, and a cut
  counts none of a loop's later context windows nor its server-tool requests.
- Free: token counting (`/v1/messages/count_tokens`, never refused for the budget either), an upstream the door cannot
  connect to, an answer whose status is not 2xx (such as a 529), and an SSE `error` before `message_start`.
- A cut: any other failure after the request went out, such as a reset or a time-out before or after the headers, an
  SSE `error` after `message_start` (so each mid-stream `overloaded_error`, which Claude Code may retry, is a cut), or
  an answer still under way 5 seconds after SIGTERM. A cut counts the request's `max_tokens` as output (at most the
  model's `contextTokens`) and the last input counters it saw, or, when none came, the model's `contextTokens` as
  1-hour cache writes. So a reset before `message_start` costs a whole context window: with a window of a million
  tokens and a `max_tokens` of 128,000 (what Claude Code asks for), at $10 per million 1-hour cache-write tokens and
  $25 per million output tokens, a cut costs $10 + $3.20 = $13.20; network errors alone can so end a small budget.
- `max_tokens`: a `/v1/messages` request without a positive integer `max_tokens` is refused, 403 `permission_error`
  naming the rule, before it goes out.
- Places: at most 8 requests under way at once, token counting included; more wait for a place. A request whose client
  hangs up while it waits never goes out.
- The budget: when a message request takes its place, the cost so far (every counted answer, and each answer under way
  at its last input) is compared with the budget; once it reaches it, the request is refused with 403
  `permission_error` "the run's budget is spent", which Claude Code does not retry, and `budgetExceeded` turns true.
  The budget never cuts an answer under way, so the cost can pass the budget by the output of each answer in flight.
  The worst case: 8 places taken before any `message_start`, each at `contextTokens` of input and its `max_tokens` of
  output, so 8 times a cut's cost past the budget ($105.60 at the rates above); more with server tools, whose
  `iterations` can bill several context windows.
- `/out/usage.json` (`DoorUsage`, format 1): `requests` sent upstream per endpoint; `refusals`, every answer the door
  made itself, per rule (`token`, `path`, `body`, `query`, `anthropicVersion`, `beta`, `field`, `model`,
  `contextManagement`, `tool`, `message`, `content`, `maxTokens`, `budget`, and `stopping`); `models`, per model
  `inputTokens`, `outputTokens`, `cacheWrite5mTokens`, `cacheWrite1hTokens`, `cacheReadTokens`, `serverToolRequests`
  and `costNanoUsd`; the total `costNanoUsd`; and `budgetExceeded`. Written empty before `GET /ready` answers (an
  `/out` that cannot be written exits 2), after each counted answer and each refusal, and at the end, each time whole
  through a temporary file and a rename. A later write that fails is logged on stderr and the next tries again; a final
  write that fails exits 1.
- SIGTERM: no request starts any more. The door stops accepting and closes its idle connections, so a new request
  finds the door closed (a connection error); a request that waits for a place answers 503 `api_error` "the door is
  stopping". The door waits up to 5 seconds for the answers under way, counts each still under way as a cut, writes
  the usage and exits 0.
- The log line: a forwarded request's line comes at its end, with its counted tokens and cost (`in=… out=… cw5m=…
  cw1h=… cr=… tools=… nanoUsd=…`, and `cut`, or `free`); a method or a path the client chose freely is escaped and
  cut to 64 characters, as a model without a price is.

```json
{"format": 1, "requests": {"/v1/messages": 1}, "refusals": {"budget": 1},
 "models": {"claude-opus-5-5": {"inputTokens": 10, "outputTokens": 5, "cacheWrite5mTokens": 0,
   "cacheWrite1hTokens": 0, "cacheReadTokens": 0, "serverToolRequests": 0, "costNanoUsd": 175000}},
 "costNanoUsd": 175000, "budgetExceeded": true}
```

**Caveats.** `sandbox-door-container` starts the door in a run and stops it after more than its 5 seconds and its last
write; `sandbox-door-usage` reads `usage.json` into the run's end; until then no run has a budget. The cost is an
estimate, not the bill: the upper bound holds only without server tools.

## 4. `door.json` in `sandbox-door`'s item 3

**Where.** `docs/guide/agents.md`, the `door.json` bullet of `sandbox-door`'s item 3.
**Text.** Add `budget` to the fields, and to the exit-2 causes: a missing budget, one of 0 or below, a budget of more
than 9 decimal places and a rate of more than 6. The log line bullet takes item 3's last bullet above.
**Caveats.** None.

## Blocking

None.

## Status

Proposed text only; no protected file changed, no prose written yet. After code review 2, rebased on main c4fe61ad,
these ran on the branch's tree, all passing; the head that holds this text differs from it only in this Status and in
`openspec/changes/sandbox-door-container/`, from its rebase on main 12aeff84:
`cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p cicada-sandbox
--all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox --all-features --test door` (54); `cargo
doc -p cicada-sandbox --no-deps`; `cargo test -p cicada-agents` (80); `scripts/ci/feature-builds.sh`;
`scripts/ci/dependency-trees.sh`; `cargo test -p cicada-examples --test docs` (11); `openspec validate
sandbox-door-budget --strict`. The whole `cargo test -p cicada-sandbox --all-features` (unit 66, door 54, runner 41,
the rest 16) last ran after code review 1 (head 19ebb281); code review 2 changed only rustdoc and prose. The E2E class
`AgentRunDockerTest` is the batch gate's.
