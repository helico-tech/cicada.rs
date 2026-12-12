# Design

What the door of `sandbox-door` costs: the usage of each answer, the budget, the places, `/out/usage.json`. Split
from `sandbox-door` after its design review 8; its decisions were reviewed there in rounds 2 to 8. Version: the batch's
unreleased version; nothing breaks.

## Decisions

1. **The config.** `DoorFile` gains the `budget` in USD, required and above 0 (none, 0 or a negative one is bad
   input, exit 2: a run that may spend nothing is a mistake; round 1, B2); the
   `prices` of `sandbox-door` give each model's rates and `contextTokens`. No consumer writes `DoorFile` before
   `sandbox-door-container`, so the field joins `format: 1`.

2. **The exchange is the door's, not the client's** (round 8, B1). A request first takes one of the 8 places of
   decision 5; only then does its upstream exchange start, in a task of its own, and the client's handler only relays
   it. A request whose client hangs up while it waits for a place never goes out (round 1, note 2). A client that goes away, before or after the answer's headers, ends
   the relay, not the exchange: the door reads the upstream answer to its end, counts it, and only then frees its
   place. So an answer that is not streamed, whose headers come after the whole billed answer, is counted though its
   client hung up, and hanging up frees no place.

3. **Usage.** A stream is complete at its `message_stop`, a JSON body when read whole (up to 32 MiB). Each counter is
   the last value seen in `message_start` or a `message_delta`, or the body's `usage`; with `usage.iterations` the
   entries are summed, with the top-level server-tool counts; a cache write the usage does not split is priced at the
   1-hour rate. Counted per model: input, output, 5-minute and 1-hour cache-write, cache-read tokens and server-tool
   requests; the cost in whole nano-dollars, priced by the request's checked `model` (the answer's may be a dated id
   without a price). The catalog gives a model's highest price tier, so the cost is not lower than the bill while
   `serverTools` is empty (`sandbox-door` refuses a compaction edit and `fallbacks`, the other sources of
   `iterations`; round 2). With server tools it is an estimate that can be low: a loop's `iterations` may run on
   another model, priced here at the request's, and a cut counts none of the loop's later context windows nor its
   server-tool requests; the handoff and `sandbox-door-catalog`'s catalog say so (round 1, B1). Sums saturate at the
   largest number rather than wrap (round 1, note 1). A price is read as an exact decimal of at most 6 places, in
   micro-dollars per million tokens, and each counter's cost is that times its tokens divided by 1,000, rounded up to
   whole nano-dollars; the budget is read as nano-dollars, at most 9 places (round 2, note 2).

4. **Failures.** Free: an upstream the door could not connect to, an answer whose status is not 2xx, an SSE `error`
   before `message_start` (no message was begun, and the agent cannot cause one), and token counting. Every other
   failure is a cut: a reset or time-out after the request went out, before or after the headers; an SSE `error`
   after `message_start`; an answer under way at SIGTERM's end. A cut counts its `max_tokens` as output and the last
   input counters it saw, or, when none came, the model's `contextTokens` in the 1-hour cache-write counter, priced at
   that rate, the highest input rate (round 2, B2) (round 1, Q1, decided in the loop: a reset before `message_start` can so end a small budget on network
   errors alone; the handoff names it, with its size: with a context window of a million tokens and a `max_tokens` of
   128,000, about $10 a cut on the largest model, and the worst overshoot 8 times that; round 2, Q1, decided in the
   loop). A cut's output is its `max_tokens`, at most the model's `contextTokens`; a
   `/v1/messages` request whose `max_tokens` is missing or not a positive integer is refused (403, naming the rule)
   before it takes a place (round 1, note 1). Not taken: refusing requests without `stream`, as Claude Code may fall
   back to them.

5. **The budget.** At most 8 requests at once, token counting included; more wait for a place. Token counting costs
   nothing and is never refused for the budget (round 1, note 2). A message request is checked when it takes its place:
   once the cost so far (every counted answer, and each answer under way at its last input) reaches the budget, it is
   refused with 403 `permission_error` "the run's budget is spent", which Claude Code does not retry, and
   `budgetExceeded` turns true. The budget never cuts an answer under way, so the answers in flight can pass it by
   their own output: one per place. The agent holds the run token (ADR 0097 part 7), so the worst case is 8 places
   taken before any `message_start`, each at `contextTokens` of input and its `max_tokens` of output, more with server
   tools, whose `iterations` can bill several context windows. Not taken: reserving each request's `max_tokens`, as
   Claude Code asks for 128,000 on every request (`sandbox-door/recording.md`).

6. **`/out/usage.json`** (`DoorUsage`, `format: 1`, always built, as `sandbox-door-usage` reads it): `requests`, the
   requests sent upstream per endpoint; `refusals`, every answer the door made itself, per rule (the token, the path,
   the body, each rule of `sandbox-door`, the budget); per model the tokens and server-tool requests and their
   `costNanoUsd`; the total `costNanoUsd` (whole nano-dollars); and `budgetExceeded` (round 1, note 3); written empty
   before `GET /ready` answers (an `/out` that cannot be written exits 2), after each counted answer and each refusal,
   and at the end, each time to a temporary file and a rename. A write that fails later is logged on stderr and the
   next tries again; a final write that fails at SIGTERM exits 1. One task writes the file; the exchanges send it
   their counts, so no two writes race (round 2, note 3). On SIGTERM no request starts any more: one that waits for a
   place, or comes, answers 503 `api_error` "the door is stopping" (round 2, B1). The door waits up to 5 seconds for
   the exchanges under way (decision 2's tasks), counts each still under way as a cut, writes the file and exits 0.
   `sandbox-door-container` gives the door more than that before it kills it.

## Tests

In-process, as `sandbox-door`'s, with the fake upstream: a stream passed in pieces and counted, input grown in its
last `message_delta`, `iterations` summed, both cache-write prices; a JSON answer counted; a client that hangs up
before a non-streamed answer's headers, still counted while a 9th request waits for its place; a cut stream at
`max_tokens` and its last input; SSE `error` before and after `message_start`; a reset after the request went out,
with and without `stream`; a 529 and an unreachable upstream at nothing; the budget spent and the next request
refused, one under way ending whole, `budgetExceeded` only after a refusal, a waiting request refused when it takes
its place; a waiting request whose client hangs up never sent; token counting not refused for the budget; a missing
`max_tokens` refused and a huge one counted at `contextTokens`; a missing, zero and negative `budget` exiting 2;
`usage.json` written empty before ready, after a refusal, a failed write logged and retried; SIGTERM with an answer
still under way after 5 seconds counted as a cut, a request waiting for a place answering 503, and a final write that
fails exiting 1; costs rounded up at a price of $0.0375 per million tokens.

## Breakage

- Nothing breaks for a host: no consumer writes `DoorFile` before `sandbox-door-container`. If `sandbox-door` is
  released before this change, the changelog names the required `budget` as a break of `door.json` for anyone who wrote
  it by hand (round 2, note 4).
- Handoff: the budget's rules for the agents guide (the upper bound and that server tools void it, a cut at
  `max_tokens`, each mid-stream `overloaded_error` a cut that Claude Code may retry, a reset before `message_start`
  counted as a whole context window, the overshoot and its worst case, the usage file); the `cicada-sandbox` row of
  `docs/architecture.md` (round 1, note 4).

## Design review

Round 2 (`sandbox-door-budget.design.2`, not yet): B1 no request starts after SIGTERM (503); B2 a cut's estimate in
the 1-hour cache-write counter; B3 the spec's requirements no longer contradict the free failures, token counting and
the exit codes, and scenarios added. Notes taken: compaction edits refused in `sandbox-door`, rounding to nano-dollars,
one writer, the break of `budget` if released apart. Q1 decided in the loop: the size of a cut named in the handoff. No
round 3: each fix is a line and a scenario.

Round 1 (`sandbox-door-budget.design.1`, not yet): B1 the upper bound holds only without server tools; B2 a bad
budget, SIGTERM's cuts and a failed final write get scenarios. Notes taken: `max_tokens` checked and capped, saturating
sums; a place before the exchange starts, token counting in the places but not refused; `DoorUsage`'s fields; the
handoff's architecture row and the door's stop in `sandbox-door-container`. Q1 decided in the loop: a reset before
`message_start` counts a whole context window, named in the handoff. Note 5 (size): checked when the tasks are
written.
