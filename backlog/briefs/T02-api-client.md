# T02 — The API client

Source: ADR 0108. This task needs a design first: the design is the public API, written as a user's code.

## What it is

The TypeScript counterpart of `ActorClient` (`crates/cicada-client/src/lib.rs`): a thin, hand-written layer over the
wire types of T01. As a user writes it (the design fixes the names):

```ts
import { Cicada } from "@helico-tech/cicada";

const cicada = new Cicada("http://127.0.0.1:8080", { token: process.env.CICADA_TOKEN });
const counter = { type: "counter", key: "a" };

await cicada.create(counter, { total: 0 });
const sent = await cicada.send(counter, "Add", { amount: 5 });
const outcome = await cicada.waitOutcome(sent.id, { timeoutMs: 5_000 });
const state = await cicada.state<{ total: number }>(counter);
for await (const change of cicada.changes({ signal })) console.log(change);
```

## Rules it must keep

Read how `ActorClient` does each, and do the same:

- **A send is safe to repeat.** The client makes the message id before the first try and uses the same id on every
  retry; it retries on a transport error and on 503, with a backoff, up to a limit.
- **Addresses are percent-encoded** part by part.
- **Errors have types.** A problem document (`urn:cicada:problem:…`) becomes an error class a caller can test for:
  not found, conflict, invalid, unauthorised, unavailable, and one for the rest, each with the document.
- **The change stream uses `fetch`**, not `EventSource`, which cannot send a token. It parses server-sent events,
  ends cleanly on an `AbortSignal`, and reconnects from the last event id.
- **Large integers survive.** A JSON integer outside the safe range of `number` is read as `bigint` and written
  back without loss, with the source text that `JSON.parse` and `JSON.rawJSON` give in Node 26. A test reads and
  writes 2^63 − 1.
- **`fetch` with `redirect: "manual"`** and a timeout through an `AbortSignal` on every call.
- No dependencies.

## What it covers

Everything an application or a script does: actors (create, read, list, delete, children, mailbox, pause and
resume), messages (send with delay, time, id, retry and retention; read; cancel; retry; deliver now; list),
outcomes, types, rows of a projection, health. It does not cover the lease routes: those are the worker's (T04).

Waiting: `waitOutcome` and `waitState`, each with a deadline and an error of its own for a timeout, as K02 does in
Rust.

## Tests

- Unit tests against a fake `fetch`: every method's request (method, path, body, headers) and its answers, the
  retry of a send with one id, each error class, the event stream cut in the middle of an event, the integers.
- `test/live.test.ts`: the same calls against a real node. It skips unless `CICADA_SERVER` is set. Run it once
  against the sample service (`cargo run -p sample-service -- serve --store /tmp/x.db --no-auth`, or what its
  README says) and give the numbers in your report. The gate runs it from T09 on.

## Done when

- [x] The example above type-checks and runs against a node.
- [x] Every rule above has a test that fails without it.
- [x] `npm run check` and `npm test` pass; the live tests pass against the sample service.
- [x] `docs/guide/typescript.md` has the client's section: the calls, the errors, waiting, the change stream, large
      integers, and that this is for servers and scripts, not browsers.

## Check

```sh
bash scripts/ci/typescript.sh
CICADA_SERVER=http://127.0.0.1:8080 npm test --prefix typescript
```

## Out of scope

Typed references from contracts: T03. Flows: T08.

## Design

As a user writes it. Every name below is an export or a method of `Cicada`:

```ts
import { Cicada, ConflictError, NotFoundError, UnavailableError, WaitTimeoutError } from "@helico-tech/cicada";

const cicada = new Cicada("http://127.0.0.1:8080", { token: process.env.CICADA_TOKEN });
const counter = { type: "counter", key: "a" };          // the key as it is: "jan@x.nl" is encoded here
type Counter = { total: number };

await cicada.create(counter, { total: 0 }, { labels: { repo: "mono" } });   // { address, created }
const sent = await cicada.send(counter, "Add", { amount: 5 }, {             // { id, deliverAt, duplicate }
  delay: "30s", retry: { maxAttempts: 4, backoff: { kind: "exponential", initial: "1s", max: "1m" } },
});
const outcome = await cicada.waitOutcome(sent.id, { timeoutMs: 60_000 });
await cicada.sendAndWait(counter, "Add", { amount: 5 }, { timeoutMs: 5_000 });   // both in one: an outcome
if (outcome?.status === "failed") console.error(outcome.error);
const full = await cicada.waitState<Counter>(counter, s => s.total >= 5, { timeoutMs: 5_000 });
const state = await cicada.state<Counter>(counter);     // Counter | null

for await (const address of cicada.list({ prefix: "counter/", labels: { repo: "mono" } })) console.log(address);
const page = await cicada.rows<Finding>("code-findings", { filter: { repo: "mono" }, limit: 50 }).page(cursor);
for await (const change of cicada.changes({ prefix: "counter/", signal })) {
  if (change.type === "resync") await reload(); else await reread(change.address);
}
```

| Group | Methods |
| --- | --- |
| Actors | `create`, `get`, `state`, `delete`, `pause`, `resume`. Lists: `list`, `listWithState`, `children`, `mailbox` |
| Messages | `send`, `message(id)`, `cancel(id)`, `retry(id)`, `deliverNow(id)`. Lists: `messages` (pending), `outcomes` |
| The rest | `types()`, `type(name)`, `rows` (a listing), `health()`, `waitOutcome`, `sendAndWait`, `waitState`, `changes` |

- **An actor** is `{ type, key }` with the plain key (`"_"` for a singleton), or a string: the address as every answer
  and hint gives it. A bad one, and a bad base URL, is a `TypeError` before any request.
- **One thing that is not there is a value**, as in `ActorClient`: `null` from `get`, `state`, `message`, `type`,
  `retry`, `deliverNow` and both waits; `false` from `delete`, `pause` and `resume`; `cancel` answers `"cancelled"`,
  `"running"`, `"finished"` or `"notFound"`. Only the API's own 404 counts; one of a wrong base URL throws.
- **A listing** is `AsyncIterable` over every page, or `.page(cursor?)` gives `{ items, next }`. `children`, `mailbox`
  and `rows` of something absent throw `NotFoundError`, so a loop needs no `null`.
- **Errors**, all a `CicadaError`: `ApiError` has `status` and `problem`, and is the class for the rest; its subclasses
  are `NotFoundError` (404), `ConflictError` (409), `InvalidError` (400, 413, 422), `UnauthorizedError` (401, 403) and
  `UnavailableError` (408, 429, 502, 503, 504). `ConnectionError`: no whole answer came, a timeout included.
  `ResponseError`: a success that is not what the API sends. `WaitTimeoutError`, with `last`, what the last read gave.
- **Options**: `token`, `timeoutMs` (10 s per request), `sendAttempts` (3), `retryDelayMs` (200, doubled) and `fetch`.
- **A duration** is milliseconds, `"30s"` (`ms`, `s`, `m`, `h`, `d`) or ISO-8601; it is sent as ISO-8601. The node
  takes only that, although the generated wire types also allow a number in `retry` and `retention`.
- **Waiting** reads at once, then after 50 ms, doubled up to 1 s; `timeoutMs` is 30 s unless set, `signal` ends it.
  One last read, of 2 s at most, starts at the deadline.
  Unavailable answers and transport errors are asked again. `waitOutcome` gives the message with any end, a failure too;
  `null` says there is no record: an unknown id, or one whose record was removed at its end. `waitState` gives the
  state that fits, `null` when the actor is absent.
- **`sendAndWait`** is `send` and then `waitOutcome`, with the options of both; `timeoutMs` covers the wait after the
  send.
- **A reference** is `ActorRef<State, Messages>`: `type`, `key` and a type-only mark of its state and messages, by
  default unknown. `create`, `send`, `state`, `waitState` and `sendAndWait` read their types from it, so the references
  T03 generates are checked by the same signatures. T02 makes no such reference; a type test shows that one works.
- **Changes** reconnect after an end, a transport error, 45 s of silence or an unavailable answer, after 1 s doubled up
  to 30 s. Before the first connection an error throws, so a wrong URL shows at once. `signal` or `break` ends the loop.
- **Large integers**: `bigint` when read outside the safe range, in every body; so `ord` of a row is `number | bigint`.

**On the wire**: only today's routes and bodies; nothing is stored. **What breaks**: nothing; `wire` and `version` stay.

**Changed from the brief**: no "last event id". The node sends no ids and has no replay (ADR 0035): every connection
starts with `resync`, which asks for a full read and so covers the gap. A `Last-Event-ID` header would do nothing.

**Not taken**
- `null` from `list`-like calls on something absent, as Rust does: every loop would need a check first.
- A predicate that returns a value or `undefined`, as `wait_state` in Rust: `s => s.total >= 5` would end at `false`.
- `waitOutcome` that throws on a failed message: a failure is an answer here, as in `message(id)`.
- A `signal` on every call: each has a timeout; only waits and the stream are long.
- A `user agent`, `headers` or token-refresh option: a wrapped `fetch` does each.
- Left for a later task, as the brief does not name them: purge, bulk calls, caused messages, nodes,
  workers, turns, watches, stats, the change stream of a projection, registering and removing types (T04 has the first).
