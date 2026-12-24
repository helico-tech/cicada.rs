# T05 — Actors in TypeScript: a schema builder, `defineActor` and a turn in a test

Source: ADR 0108, decision 5. This task needs a design first. It comes after T04.

## Problem

The prototype's actor is mostly schema written twice: a JSON Schema object and a parse function by hand for the
state and for each message (see `example/counter.ts` on the prototype's branch: 30 lines before the handler).

## Change

As a user writes it (the design fixes the names):

```ts
import { defineActor, t, Worker } from "@helico-tech/cicada/worker";

export const counter = defineActor({
  type: "counter",
  state: t.object({ total: t.int() }),
  messages: { Add: t.object({ amount: t.int() }) },
  handle(turn, message) {
    if (message.type === "Add") turn.state.total += message.payload.amount;
  },
});

await new Worker({ server, token, actors: [counter] }).run(signal);
```

1. **`t`**: object, string, boolean, number, integers by size (those that fit a `number`, and 64-bit ones as
   `bigint`), array, optional, nullable, literal, enum, tagged union, record and any JSON. Each gives three things
   from one definition: the JSON Schema for the contract, a parse that checks a value, and the TypeScript type. A
   plain `{ schema, parse }` pair is still accepted, as the conformance app needs it.
2. **What a turn can do** is what a turn over HTTP can report: read and set the state, the message with its id and
   headers, the time, send (with delay, time, id, retry and retention), send to itself, create and create a child,
   cancel a message, watch, stop, and fail for good or for a retry. Take the list from `TurnEffects` and `TurnReport`
   in the worker's protocol and from `crates/cicada/src/api/leases`; name what a Rust turn can do that a leased turn
   cannot.
3. **A typed reference**: `counter.ref("a")` works with the client of T02, like the generated references of T03.
4. **A turn in a test**, in the entry `@helico-tech/cicada/testing`, without a node:

   ```ts
   const result = await testTurn(counter, { state: { total: 1 }, message: { type: "Add", payload: { amount: 2 } } });
   assert.deepEqual(result.state, { total: 3 });
   assert.deepEqual(result.sent, []);
   ```

The contract a definition gives must be stable: the same definition gives the same canonical text and hash on every
run and every machine.

## Done when

- [x] The counter above runs against a real node (a live test), and a state that does not fit its schema is refused
      by the node at create.
- [x] Tests of every builder of `t`: its schema, what its parse accepts and refuses, its type (type-level tests).
- [x] A test: a contract built with `t` for the conformance type's shape; say in your report whether its hash can
      equal the fixture's, and why the plain form stays needed if not.
- [x] Tests of `testTurn`: state, sends, creates, a failure, a stop.
- [x] The referee still passes. `docs/guide/typescript.md` has the section on actors and on testing a turn.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Support for other schema libraries.

## Design

**What a user writes.** The types of this section were tried with the compiler (inference, narrowing, refusals).

```ts
import { defineActor, type Infer, notifications, PermanentFailure, t, Worker } from "@helico-tech/cicada/worker";

const item = t.object({ sku: t.string(), count: t.int(), note: t.optional(t.string()) });
type Item = Infer<typeof item>;                       // { sku: string; count: number; note?: string | undefined }

export const order = defineActor({
  type: "order",
  state: t.object({ items: t.array(item), cents: t.int64(), status: t.enum(["open", "paid"]) }),
  messages: {
    ...notifications,                                 // Failed and Stopped, for an actor that watches
    Add: item,
    Pay: t.union("by", { card: { token: t.string() }, cash: {} }),   // { by: "card"; token } | { by: "cash" }
    Expire: t.object({}),
  },
  handle(turn, message) {
    if (message.type === "Add") {
      if (turn.state.status === "paid") throw new PermanentFailure("the order is paid");   // any other error: a retry
      turn.state.items.push(message.payload);
      turn.sendSelf("Expire", {}, { delay: "1h", id: `${turn.message.id}/expire` });
    } else if (message.type === "Pay") {
      turn.state.status = "paid";
      turn.createChild(receipt.ref(turn.message.id), { sent: false });
      turn.watch(receipt.ref(turn.message.id));
      turn.send(receipt.ref(turn.message.id), "Mail", message.payload);
    } else if (message.type === "Expire") turn.stop();
  },
});

await new Worker({ server, token, actors: [order, receipt] }).run(signal);
await cicada.send(order.ref("a"), "Add", { sku: "x", count: 1 });     // the client of T02, typed as T03's references
```

**The state** is `turn.state`: change it in place or assign it. When the handler returned, the worker checks it with
the codec and reports it if its JSON differs from what the turn began with; otherwise it reports `unchanged`, and the
version stays. `setState` goes: two ways to do one thing. A state that does not fit then fails the message for good.

**A turn** has `actor`, `owner`, `message`, `signal`, `state` and `now` (a `Date`: the store's time at the claim),
and:

| Call | Effect in the report |
| --- | --- |
| `send(to, type, payload, options)`, `sendSelf(type, payload, options)` | `sends`; the options of the client's `send` |
| `create(to, state, options)`, `createChild(…)` | `creates`; `labels` and `pinnedTo` |
| `cancel(id)` | `cancels`; a message sent in this turn is just not sent |
| `watch(target)`, `watchExisting(actor)`, `unwatch(target)` | `watches` |
| `pause`, `resume`, `purge`, `delete` (each of an actor) | `controls`; the brief left them out, `TurnEffects` has them |
| `stop()`; `throw new PermanentFailure(…)`; any other `throw` | `stop`; failed for good; failed, with a retry |

A target from `ref` of a definition carries its codecs beside it, so `send`, `create` and `createChild` check the value
and the message name at the call, as `sendSelf` does. Any other target is not checked: the node checks HTTP only.

A call that Rust refuses at once throws a `PermanentFailure` at once: a value of the wrong form, a cancel of the
turn's own message, a delete of itself or of what it creates, two creates of one actor that disagree, a watch without
`...notifications`. The node does not check the last one for a leased turn: the actor would fail at its first notice.

**What a Rust turn can do and this one cannot:** learn at the call that a type or a message name is not registered
(here the commit fails the message, cause `commit`); `current_time()`; the headers that a node's observers add (trace
context); and a state of any size (a report is one request, `--max-body`). Reading other actors is the client's work.

**`t`**: `object`, `string`, `boolean`, `number`, `int` (what a `number` holds exactly), `int32`, `uint32`, `int64`
and `uint64` (`bigint`), `array`, `record`, `optional` (only for a field of an object), `nullable`, `literal`, `enum`,
`union(tag, { name: fields })` and `json` (`unknown`). Each gives a `Codec`, `{ schema, parse }`, so a pair of your
own fits wherever one of `t` does. Rules:

- The schema holds every bound that `parse` checks, so the node refuses at the send what the worker would refuse. The
  live test found one exception: the node rounds an integer of at most 1,024 below -2^63 up to it. The guide says so.
- A field that is not in an `object` is allowed and dropped, as serde does: a newer sender does not break an older
  worker.
- An error names the place: `items: 0: count: expected an integer`.
- `required`, `enum` and the variants of a union are sorted, so moving lines in the source keeps the hash.
- A 64-bit field is a `bigint` in a turn. A client reads a small one as a `number`, so `ref` types it `number |
  bigint`.
- The text is not the one Rust writes (`$schema`, `title`, formats), so the hash never equals a Rust type's. To serve
  a type that Rust registered, as the conformance app does, copy its schemas into a plain pair. `notifications` does
  that.

**A turn in a test**, `@helico-tech/cicada/testing`, a new entry:

```ts
const result = await testTurn(order, { state, message: { type: "Pay", payload: { by: "cash" } }, key: "a", now });
result.state; result.stopped; result.sent; result.created; result.cancelled; result.watches; result.controls;
await assert.rejects(testTurn(order, { state: paid, message: add }), { message: "the order is paid", retryable: false });
```

`message` also takes `id`, `from`, `headers`, `attempt` and the other fields. State and effects go through JSON as on
the wire. A failed turn rejects with a `TurnFailed` (`message`, `retryable`, `cause`: what the handler threw): a
failure nobody expected then shows itself, where a value would read as "nothing sent". No node: whether a target
exists is not checked.

**On the wire and in the store:** the lease routes of today; nothing new. **What breaks** (none of it released):
`name` is `type` in `defineActor`; `setState` is gone; `new Worker` takes `server` and `token`, or a `source` as
before; `owner` may be left out and is then a random id, as in Rust. Pinned actors need it.

**Not taken**
- Keeping `setState` and a read-only `state`: the brief's counter would lose its count without a word.
- A proxy that sees changes: comparing the JSON is simpler, and the report has to be written anyway.
- Refusing unknown fields (`additionalProperties: false`): each new field would need every sender and worker at once.
- Matching the schema text of Rust with options for title and format: the plain pair does it exactly.
- `default`, ranges, lengths, patterns, descriptions and recursive types in `t`: not in the brief; the plain pair has
  them.
- A handler function per message in place of `handle`: the brief's form, and TypeScript narrows it well.
- `testTurn` that gives a failure as a value: see above. Fake time for the handler: `node:test` has it.
