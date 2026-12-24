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

- [ ] The counter above runs against a real node (a live test), and a state that does not fit its schema is refused
      by the node at create.
- [ ] Tests of every builder of `t`: its schema, what its parse accepts and refuses, its type (type-level tests).
- [ ] A test: a contract built with `t` for the conformance type's shape; say in your report whether its hash can
      equal the fixture's, and why the plain form stays needed if not.
- [ ] Tests of `testTurn`: state, sends, creates, a failure, a stop.
- [ ] The referee still passes. `docs/guide/typescript.md` has the section on actors and on testing a turn.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Support for other schema libraries.
