# Design

What the door of `sandbox-door` costs: the usage of each answer, the budget, the places, `/out/usage.json`. Split
from `sandbox-door` after its design review 8; its decisions were reviewed there in rounds 2 to 8. Version: the batch's
unreleased version; nothing breaks.

## Decisions

1. **The config.** `DoorFile` gains the `budget` in USD, required (none or a negative one is bad input, exit 2); the
   `prices` of `sandbox-door` give each model's rates and `contextTokens`. No consumer writes `DoorFile` before
   `sandbox-door-llm`, so the field joins `format: 1`.

2. **The exchange is the door's, not the client's** (round 8, B1). Each request's upstream exchange runs in a task of
   its own; the client's handler only relays it. A client that goes away, before or after the answer's headers, ends
   the relay, not the exchange: the door reads the upstream answer to its end, counts it, and only then frees its
   place. So an answer that is not streamed, whose headers come after the whole billed answer, is counted though its
   client hung up, and hanging up frees no place.

3. **Usage.** A stream is complete at its `message_stop`, a JSON body when read whole (up to 32 MiB). Each counter is
   the last value seen in `message_start` or a `message_delta`, or the body's `usage`; with `usage.iterations` the
   entries are summed, with the top-level server-tool counts; a cache write the usage does not split is priced at the
   1-hour rate. Counted per model: input, output, 5-minute and 1-hour cache-write, cache-read tokens and server-tool
   requests; the cost in whole nano-dollars, priced by the request's checked `model` (the answer's may be a dated id
   without a price). The catalog gives a model's highest price tier, so the cost is not lower than the bill.

4. **Failures.** Free: an upstream the door could not connect to, an answer whose status is not 2xx, an SSE `error`
   before `message_start` (no message was begun, and the agent cannot cause one), and token counting. Every other
   failure is a cut: a reset or time-out after the request went out, before or after the headers; an SSE `error`
   after `message_start`; an answer under way at SIGTERM's end. A cut counts its `max_tokens` as output and the last
   input counters it saw, or, when none came, the model's `contextTokens` at the 1-hour cache-write rate, the highest
   input rate. Not taken: refusing requests without `stream`, as Claude Code may fall back to them.

5. **The budget.** At most 8 requests at once; more wait for a place. A request is checked when it takes its place:
   once the cost so far (every counted answer, and each answer under way at its last input) reaches the budget, it is
   refused with 403 `permission_error` "the run's budget is spent", which Claude Code does not retry, and
   `budgetExceeded` turns true. The budget never cuts an answer under way, so the answers in flight can pass it by
   their own output: one per place. The agent holds the run token (ADR 0097 part 7), so the worst case is 8 places
   taken before any `message_start`, each at `contextTokens` of input and its `max_tokens` of output, more with server
   tools, whose `iterations` can bill several context windows. Not taken: reserving each request's `max_tokens`, as
   Claude Code asks for 128,000 on every request (`sandbox-door/recording.md`).

6. **`/out/usage.json`** (`DoorUsage`, `format: 1`, always built, as `sandbox-door-llm` reads it): the requests, the
   refusals per rule (a budget refusal included), the usage per model, the cost and `budgetExceeded`; written empty
   before `GET /ready` answers (an `/out` that cannot be written exits 2), after each counted answer and each refusal,
   and at the end, each time to a temporary file and a rename. A write that fails later is logged on stderr and the
   next tries again; a final write that fails at SIGTERM exits 1. SIGTERM waits up to 5 seconds for the exchanges
   under way (decision 2's tasks), counts what is left as cuts, writes the file and exits 0.

## Tests

In-process, as `sandbox-door`'s, with the fake upstream: a stream passed in pieces and counted, input grown in its
last `message_delta`, `iterations` summed, both cache-write prices; a JSON answer counted; a client that hangs up
before a non-streamed answer's headers, still counted while a 9th request waits for its place; a cut stream at
`max_tokens` and its last input; SSE `error` before and after `message_start`; a reset after the request went out,
with and without `stream`; a 529 and an unreachable upstream at nothing; the budget spent and the next request
refused, one under way ending whole, `budgetExceeded` only after a refusal, a waiting request refused when it takes
its place; `usage.json` written empty before ready, after a refusal, a failed write logged and retried, SIGTERM.

## Breakage

- Nothing breaks: new fields of `DoorFile`, a new `DoorUsage`.
- Handoff: the budget's rules for the agents guide (the upper bound, a cut at `max_tokens`, each mid-stream
  `overloaded_error` a cut that Claude Code may retry, the overshoot and its worst case, the usage file).
