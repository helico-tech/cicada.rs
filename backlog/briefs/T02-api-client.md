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

- [ ] The example above type-checks and runs against a node.
- [ ] Every rule above has a test that fails without it.
- [ ] `npm run check` and `npm test` pass; the live tests pass against the sample service.
- [ ] `docs/guide/typescript.md` has the client's section: the calls, the errors, waiting, the change stream, large
      integers, and that this is for servers and scripts, not browsers.

## Check

```sh
bash scripts/ci/typescript.sh
CICADA_SERVER=http://127.0.0.1:8080 npm test --prefix typescript
```

## Out of scope

Typed references from contracts: T03. Flows: T08.
