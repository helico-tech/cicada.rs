# TypeScript: use Cicada from Node or Bun

The package `@helico-tech/cicada` is for services and scripts written in TypeScript. It talks to a Cicada node over
HTTP, and it can run [actors](#write-an-actor-in-typescript) and [durable flows](#write-a-flow-in-typescript) that you
write in TypeScript. The node keeps the store; a TypeScript program never opens it.

To see it work first, run [the quickstart](../../typescript/examples/quickstart/README.md): one actor and one flow, in
three commands. The rest of this page goes from the first call to the limits: [install](#install),
[start a node](#start-a-node), [the client](#send-a-message-and-read-the-state), [actors](#write-an-actor-in-typescript),
[flows](#write-a-flow-in-typescript), [agent runs](#run-an-agent), [tests](#test-a-flow-and-run-a-node-in-a-test) and [the limits](#limits).

## What it needs

- Node 26 or later, or [Bun](#run-it-on-bun) 1.5.0 or later.
- A project of ES modules: `"type": "module"` in its `package.json`. There is no CommonJS build.
- A running node that serves the [HTTP API](http.md). [The stock server](server.md) is one that needs no Rust.

The package has no dependencies. It is not for browsers: a node sends no CORS headers, and its tokens are for
operators and workers.

## Install

The package is a file of each [release](../../CHANGELOG.md), not of the npm registry. Install it by its URL, with the
version that your nodes run:

```sh
npm install https://github.com/helico-tech/cicada.rs/releases/download/vX.Y.Z/cicada-typescript-vX.Y.Z.tgz
```

With Bun, use `bun add` and the same URL. npm 12 refuses a URL until your project's `.npmrc` has the line
`allow-remote=root` ([install](../how-to/install.md#install-the-typescript-package)). To upgrade, install the URL of the
new release.

## Start a node

While you develop, start the [stock server](server.md#start-it-while-you-develop) with `dev`. It needs no setting and no
token, keeps its store in `./.cicada` and runs containers on your Docker:

```sh
cicada-server dev
```

It listens on `http://127.0.0.1:8080`, the address of every example here. A node that you run for others asks for
tokens: give one to `new Cicada(url, { token })` and to `new Worker({ token })`. A worker needs the
[scope](app.md#authentication) `worker`. A client that creates, sends and reads needs `read` and `worker`, and one that
deletes, cancels or pauses `operator`.

## Send a message and read the state

A node hosts nothing of yours until a worker does. The examples from here to
[Write an actor in TypeScript](#write-an-actor-in-typescript) use a type `counter` with the message `Add`, so start a
worker for it first. Save this as `counter-worker.ts` and run `node counter-worker.ts` in a terminal of its own. [The
actor section](#write-an-actor-in-typescript) explains each part:

```ts
import { defineActor, t, Worker } from "@helico-tech/cicada/worker";

const counterActor = defineActor({
  type: "counter",
  state: t.object({ total: t.int() }),
  messages: { Add: t.object({ amount: t.int() }) },
  handle(turn, message) {
    turn.state.total += message.payload.amount;
  },
});

const counterWorker = new Worker({ server: "http://127.0.0.1:8080", actors: [counterActor] });
await counterWorker.run(new AbortController().signal);
```

This program creates a counter, sends it a message, waits for the message to end and reads the state:

```ts
import { Cicada } from "@helico-tech/cicada";

const cicada = new Cicada("http://127.0.0.1:8080", { token: process.env.CICADA_TOKEN });
const counter = { type: "counter", key: "a" };

await cicada.create(counter, { total: 0 });
const sent = await cicada.send(counter, "Add", { amount: 5 });
const outcome = await cicada.waitOutcome(sent.id, { timeoutMs: 5_000 });
const state = await cicada.state<{ total: number }>(counter);
console.log(outcome?.status, state?.total); // done 5
```

An actor is `{ type, key }`. The key is the plain text, such as `jan@example.com`: the client encodes it. The key of a
singleton is `_`. Where answers and hints give an address, such as `counter/a`, pass that text as it is.

The type you give to `state` is not checked at run time. A payload is checked by the node: one that does not fit the
type's schema is an `InvalidError`. To have your editor and the compiler check both, generate
[typed actors](#typed-actors).

| Setting of `new Cicada(url, …)` | Default | What it does |
| --- | --- | --- |
| `token` | none | Sent as `Authorization: Bearer <token>` |
| `timeoutMs` | 10,000 | The time one request may take, its answer included: more than 0, at most 2,147,483,647 (24 days) |
| `sendAttempts` | 3 | How often a send is tried in all |
| `retryDelayMs` | 200 | The pause before the second try of a send, doubled for each further one |
| `fetch` | the global one | Your own `fetch`, for example to add a header or to use a proxy |

## The calls

| Call | What it gives |
| --- | --- |
| `create(actor, state, { labels, pinnedTo })` | `{ address, created }`; an actor that exists stays as it is |
| `get(actor)`, `state(actor)` | The actor with its version, labels and more; or only its state. `null` when absent |
| `delete(actor)`, `pause(actor)`, `resume(actor)` | `false` when absent. A delete also removes the actors below it |
| `send(actor, name, payload, options)` | `{ id, deliverAt, duplicate }` |
| `sendAndWait(actor, name, payload, options)` | A send and then `waitOutcome`: how the message ended |
| `message(id)` | The message and its status, `null` when there is no record |
| `cancel(id)` | `"cancelled"`, `"running"`, `"finished"` or `"notFound"` |
| `retry(id)` | Sends a failed or cancelled message again, with a new id |
| `deliverNow(id)` | Makes a waiting message due now |
| `waitOutcome(id, …)`, `waitState(actor, until, …)` | See [Wait](#wait) |
| `types()`, `type(name)` | The registered types with their JSON Schemas, and whether each is `paused` |
| `watch(watcher, target)` | Has `watcher` told when a message to `target` fails or `target` goes away; types tell of failures only. See [watches](core.md#watches). `false` when it was set already |
| `changes({ prefix, signal })` | See [Follow changes](#follow-changes) |
| `health()` | `true` when the node runs and reaches its store |

These calls list many things: `list` (addresses), `listWithState`, `children`, `mailbox`, `messages` (those that wait),
`outcomes` (those that ended) and `rows` (of a [projection](http.md#read-projections-over-http)). Loop over a listing
to get the items of every page, or read one page yourself:

```ts
for await (const address of cicada.list({ prefix: "counter/", labels: { repo: "mono" } })) {
  console.log(address);
}

// "code-findings" is a projection that your own node declares; a node without it answers 404
const findings = cicada.rows<{ repo: string }>("code-findings", { filter: { repo: "mono" }, limit: 50 });
const first = await findings.page();
const second = first.next && (await findings.page(first.next));
```

Outcomes and rows come in the order `asc`, the oldest first for outcomes; `order: "desc"` turns it around. These are the
last ten messages of one actor that ended:

```ts
const latest = await cicada.outcomes({ actor: "counter/a", order: "desc", limit: 10 }).page();
```

`actor` is that one actor. `prefix` takes every address that starts with it: `counter/a` also gives `counter/ab`. Use
one of the two: with both the call throws an `InvalidError`.

`outcomes` and `messages` have filters. The failures that nobody retried yet, with a text in their error,
and the messages that wait longest for a free node:

```ts
const open = cicada.outcomes({ status: "failed", handled: false, errorContains: "connection refused" });
for await (const failure of open) console.log(failure.id, failure.node, failure.startedAt);

const waiting = await cicada.messages({ overdue: true, limit: 10 }).page();
```

The others are `messageType`, `correlationId`, and for outcomes `since`, `until` and `node`. An empty text throws a
`TypeError`, as without the filter the call would list everything; only an empty `prefix` or `since` is left out. If you
read pages yourself, read on until `next` is null: with some filters a page holds fewer items than `limit`, or none,
while there are more ([list outcomes](http.md#list-outcomes)).

`limit` is the size of a page, not the number of items a loop sees. The pages are not one snapshot: a message that is
rescheduled in between can show up twice.

## Look at the node, and act on it

Every route of the [HTTP API](http.md) has a call, but two kinds. The lease routes belong to the worker of
`@helico-tech/cicada/worker`, and a node registers the types it hosts itself. A test fails when a new route has no call
and no such reason. The calls about one subject sit in a group on the client:

| Call | What it gives |
| --- | --- |
| `stats({ prefix })` | [The counts](http.md#count-what-is-stored) under a prefix, in total and per type in `types`: actors, paused ones, running turns, waiting and due messages, and failures with the open ones |
| `node()` | The [node that answers](http.md#ask-a-node-what-it-is): its versions, the operations it serves, its settings, and what your token may do |
| `nodes.list()`, `nodes.get(id)` | The nodes with their status and settings, and one with its running turns; `null` for an unknown id |
| `workers.list()`, `workers.get(id)` | The workers that lease turns over HTTP, with [what each says about itself](#write-an-actor-in-typescript), and one with its running turns; `null` for an id that asked for none in the last day |
| `turns.list({ node, prefix })` | The turns that run now, as a listing |
| `turns.get(actor)`, `turns.cancel(actor)` | The turn on one actor, or `null`; asks its node to stop it, `false` when none runs |
| `replaceState(actor, state, expectedVersion)` | [Repairs the state of an actor](../operations.md#repair-the-state-of-an-actor) and gives the actor as it is then, `null` for an unknown one; a `ConflictError` while a turn runs, or when its `version` is no longer the one you read |
| `purgeMailbox(actor)` | Gives the waiting messages the outcome `purged`, and tells how many; `null` for an unknown actor |
| `bulkPauseActors(selection)`, `bulkResumeActors(selection)`, `bulkDeleteActors(selection)` | `{ affected, more }`: [acts on many actors](../operations.md#pause-resume-or-delete-many-actors), at most 1000 a call. `selection` has `actors`, or a `prefix`, `labels` or both; an empty one is an `InvalidError`. A delete takes everything below each actor along |
| `caused(id)` | The messages that the turn of a message sent, as a listing |
| `bulkCancel(selection)` | `{ affected, more }`: the waiting messages of these `ids`, or of a `prefix` and `messageType`; at most 1000 a call |
| `bulkRetry(selection)`, `bulkDismiss(selection)` | `{ affected, more }`: sends failures again, or [marks them as seen](../operations.md#dismiss-a-failure). `selection` has `ids`, or filters of `outcomes`: `actor`, `prefix`, `messageType`, `errorContains`, `since`, `until`. A filter takes only failures that were neither retried nor dismissed; a retry by `ids` sends another copy each time |
| `removeType(name)` | `false` when absent; a `ConflictError` while actors of the type exist, which `bulkDeleteActors({ prefix: "NAME/" })` removes |
| `pauseType(name)`, `resumeType(name)` | [Hold every actor of a type](../operations.md#pause-a-type), also one created later, and let them go on. `false` when the type is absent |
| `projections.list()`, `projections.schema(name)` | The projections that the node declares, and the schema of a row |
| `projections.undeclared()` | The projections that are stored and that the node does not declare, with their versions |
| `projections.remove(name)` | The number of versions removed, `null` when none is stored; a `ConflictError` while the node declares it |
| `projections.changes(name, { signal })` | Hints to read the rows again, as [`changes`](#follow-changes) gives them |
| `watches.list({ watcher, target })`, `watches.remove(watcher, target)` | The stored watches; `false` when there is none to remove |

One thing that is not there is a value, as everywhere: `null` for a read, `false` for a change. A bulk call stops at 1000
messages or actors, and `bulkDeleteActors` and `bulkRetry` with a filter also after 5 seconds; call it again while
`more` is true.

**A bulk call refuses a filter that is `undefined` or `null`**, and a field that it does not take, such as `node`. In a
listing `undefined` means "no filter". Here a variable that you forgot to set would select every message or actor
under the prefix, and a dismissal or a delete has no undo. So the call throws a `TypeError` that names the
field, and sends nothing. Leave a filter out when you do not want it.

```ts
const node = await cicada.node();
if (!node.operations.includes("startFlowRun")) console.log("this node has no routes of flow runs");
if (node.caller.scopes.includes("operator")) console.log("this token may change everything");

const overview = await cicada.stats({ prefix: "counter/" });
console.log(`${overview.actors} actors, ${overview.pending} waiting, ${overview.openFailed} open failures`);
for (const of of overview.types) console.log(of.type, of.due, "due since", of.oldestDue);
for await (const address of cicada.list({ prefix: "counter/", paused: true })) console.log(address, "is paused");

for await (const running of cicada.turns.list({ prefix: "counter/" })) {
  if (running.cancelRequested) continue;
  console.log(running.actor, "runs on", running.node);
}

// The list is the dry run: the same filter then takes the same failures, a thousand at a time.
const refused = { prefix: "counter/", errorContains: "connection refused", until: new Date() };
for await (const failure of cicada.outcomes({ ...refused, status: "failed", handled: false })) console.log(failure.id);
let retried = await cicada.bulkRetry(refused);
while (retried.more) retried = await cicada.bulkRetry(refused);

// Nobody will retry these. They leave the open failures, and nothing is deleted.
await cicada.bulkDismiss({ prefix: "counter/", errorContains: "account closed" });

for await (const hint of cicada.projections.changes("code-findings")) {
  if (hint.type === "resync") console.log("read all rows again");
  else console.log("read the rows of", hint.source, "again");
  break;
}
```

[The dashboard example](../../typescript/examples/dashboard/README.md) puts these calls together in one script: runs,
open failures, workers and the log of a container, with a `read` token.
[Build a UI or a script](http.md#build-a-ui-or-a-script) says which data has hints and what to poll.

For a call that does not exist, use `fetch` with the types in `wire`, which are generated from
[openapi.json](../openapi.json): `wire.paths` has every route.

## Send

A send is safe to repeat. The client makes the message's id before the first try and keeps it on each try, so the node
takes the message once, even when an answer was lost. It tries again when the node cannot be reached or answers 503.
To try again later yourself, pass the same `id`. No other call is repeated.

```ts
await cicada.send(counter, "Add", { amount: 5 }, {
  delay: "30s",
  retry: { maxAttempts: 4, backoff: { kind: "exponential", initial: "1s", max: "1m" } },
  retention: { done: { kind: "remove" }, failed: { kind: "for", age: "7d" } },
});
```

The other options are `id`, `deliverAt` (a `Date` or ISO-8601 text), `correlationId` and `headers`. A duration is
milliseconds, a number with `ms`, `s`, `m`, `h` or `d`, or ISO-8601 such as `"PT30S"`. `retry` is about the actor's
[handler](core.md#retry), not about the request.

A message to an actor that does not exist is a `NotFoundError`, unless its type has a
[first state](core.md#create-an-actor): then the message creates the actor.

## Wait

`waitOutcome` waits until a message ended. A message that failed is an answer, not an error that is thrown, so look at
its `status`. `sendAndWait` does the send too, with the options of both; its
`timeoutMs` covers the wait after the send.

```ts
const added = await cicada.sendAndWait(counter, "Add", { amount: 5 }, { timeoutMs: 5_000 });
if (added?.status === "failed") console.error(added.error);
```

`null` means that there is no record of the message: the id is unknown, or its `retention` removed the record when it
ended.

`waitState` waits until the state fits, and gives that state. It gives `null` when the actor does not exist; it does
not wait for one to appear.

```ts
type Counter = { total: number };
const full = await cicada.waitState<Counter>(counter, s => s.total >= 10, { timeoutMs: 60_000 });
```

- The time limit is 30 seconds when you set none. When it is over, the wait reads one last time, so `timeoutMs: 0` reads
  once. Then it throws a `WaitTimeoutError`. Its `last` is what the last read gave, and its `cause` why the last read
  failed, if it did. The message or the actor is unchanged. A node that does not answer the last read holds the error up
  by 2 seconds at most.
- A wait goes on while the node restarts or cannot be reached. A wrong host looks the same, so `cause` tells you.
- `signal`, an `AbortSignal`, ends a wait early. The wait then throws the signal's reason.
- In `sendAndWait` the `signal` does not end a send that is under way. When it aborts during the send or after it, the
  call throws the signal's reason, which does not have the message's id. The message may have been sent. To find it
  again, pass an `id` of your own. When the send itself fails, the call throws the error of the send, also after an
  abort.
- A wait asks again after 50 ms, then less and less often, up to once a second.

## Errors

One thing that is not there is a value: `null` or `false`. A listing of something that is not there, and everything
else that goes wrong, throws. Every error is a `CicadaError`:

| Error | When |
| --- | --- |
| `NotFoundError` | 404, for example a send to an absent actor of a type without a first state, or a wrong URL |
| `ConflictError` | 409, for example an id that another message has |
| `InvalidError` | 400, 413 or 422: the node refused the request |
| `UnauthorizedError` | 401 or 403: the token is absent, unknown, lacks the scope or is limited to other types |
| `UnavailableError` | 408, 429, 502, 503 or 504: the node cannot answer now |
| `ApiError` | Any other status. The five above are kinds of it |
| `ConnectionError` | No whole answer came, or not in time. What you asked for may have happened |
| `ResponseError` | A success that is not what the API sends, for example from another server |
| `WaitTimeoutError` | The time of a wait ran out |

An `ApiError` has `status` and `problem`, the node's [problem document](http.md#errors-and-limits). Its `problem.type`
says exactly what is wrong. The client does not follow redirects: one is an `ApiError`.

```ts
import { InvalidError, NotFoundError } from "@helico-tech/cicada";

try {
  await cicada.send({ type: "counter", key: "nobody" }, "Add", { amount: 5 });
} catch (error) {
  if (error instanceof NotFoundError) console.error("create it first");
  else if (error instanceof InvalidError) console.error(error.problem.detail);
  else throw error;
}
```

A wrong argument, such as an empty key, a malformed URL or a `NaN` in a payload, is a `TypeError` before any request.

## Follow changes

`changes` tells you which actors to read again. It never says what changed:

```ts
const stop = new AbortController();
process.once("SIGTERM", () => stop.abort());

for await (const change of cicada.changes({ prefix: "counter/", signal: stop.signal })) {
  if (change.type === "resync") {
    for await (const actor of cicada.listWithState<Counter>({ prefix: "counter/" })) {
      console.log(actor.address, actor.state.total);
    }
  } else {
    console.log(change.address, (await cicada.state<Counter>(change.address))?.total ?? "gone");
  }
}
```

- `resync` asks you to read everything again. It is the first hint of every connection.
- The client connects again by itself when the node restarts or the connection is lost, after 1 second and then less
  often, up to every 30 seconds. The node keeps no history and gives its events no ids, so nothing is replayed: the
  `resync` of the new connection covers what you missed.
- The first connection throws when it fails, so a wrong URL shows at once. A refusal later, such as a 401, throws too,
  and so does a stream that is not UTF-8.
- An abort of `signal` ends the loop without an error. So does a `break`.

[Follow changes over HTTP](http.md#follow-changes-over-http) says what the hints cover.

## Large integers

A Rust actor can hold integers that a `number` cannot, such as 9223372036854775807. The client reads an integer outside
the safe range of `number` as a `bigint`, in states, payloads and rows, and writes a `bigint` as the same integer.
Smaller ones stay a `number`, so the type of such a field is `number | bigint`:

```ts
const ledger = await cicada.state<{ balance: number | bigint }>({ type: "ledger", key: "a" });
const cents = BigInt(ledger?.balance ?? 0) * 100n;
```

The answers have a few such integers of their own: `seq` of a message, `version` of an actor and `ord` of a row. Only
`ord` has the type `number | bigint`. The others have the type `number`, but are a `bigint` too beyond 2^53, a count no
store is expected to reach.

A field for fractions, such as an `f64` in Rust, has the type `number`. It can come back as a `bigint` too, when its
value is a whole number beyond 2^53: PostgreSQL keeps 1e17 as `100000000000000000`, which reads as an integer. Where
that can happen, use `Number(value)`.

`JSON.stringify` of your own refuses a `bigint`; the client's calls do not.

## Typed actors

Every actor type has a [contract](core.md#the-contract-of-a-type): the JSON Schemas of its state and its messages. The
package's command `cicada-ts gen` writes TypeScript types from them. Take the contracts from a running node:

```sh
npx cicada-ts gen --server http://127.0.0.1:8080 --out src/cicada.gen.ts
```

It writes every type the node knows, also those that only its workers host. A node with tokens needs yours in
`CICADA_TOKEN`. Without a node, give a folder with contract files, such as the
[snapshots of your Rust tests](core.md#contract-snapshots):

```sh
npx cicada-ts gen --contracts ./contracts --out src/cicada.gen.ts
```

The file has one function for each type. It takes a key and gives a reference that knows its state and its messages:

```ts
import { Cicada } from "@helico-tech/cicada";
import { counter } from "./cicada.gen.ts";

const cicada = new Cicada("http://127.0.0.1:8080", { token: process.env.CICADA_TOKEN });

await cicada.create(counter("a"), { total: 0 });
await cicada.send(counter("a"), "Add", { amount: 5 }); // "Add" and its payload are checked
const state = await cicada.state(counter("a")); // typed as the state
console.log(state?.total);

const add: counter.Messages["Add"] = { amount: 5 };
const empty: counter.State = { total: 0 };
```

A wrong message name, a wrong field or a payload you forgot does not compile. A message without fields needs no
payload. The types have the name of the function: `counter.State`, `counter.Messages` and the types inside them.

- A flow, a type whose contract has the message `Continue` and a state with an `input` and a `journal`, has also a
  constant with `Flow` after its name, such as `flowsSignUpFlow`, and the types `Input` and `Output` in its namespace.
  See [Run a flow from a client](#run-a-flow-from-a-client).
- The function of `cicada.rate-limiter` is `cicadaRateLimiter`. A name that JavaScript reserves gets a `_`: `delete_`.
- A field with a default is optional, also in the state you read, as its contract does not require it.
- An integer of 64 bits is `number | bigint`; see [Large integers](#large-integers).
- A schema that the command cannot translate becomes `unknown`, with a comment that names the keyword.
- Lengths, ranges and patterns are not in the types. The node still checks them.

The output is the same for the same contracts, so commit the file and run the command again when a contract changes.
The types are checked when you compile, not at run time: a node with another version of the contract can answer
something else.

To import the file by its `.ts` name, as Node runs it, set `allowImportingTsExtensions` or
`rewriteRelativeImportExtensions` in your `tsconfig.json`. A project that is built first can import
`./cicada.gen.js`.

### Ready-made actors

For the [ready-made actors](actors.md) you generate nothing: the package has their references in
`@helico-tech/cicada/actors`. This script gives a [permit pool](actors.md#permit-pool) more room, shows who waits in its
queue and since when, and clears the [dead letters](actors.md#dead-letters) of more than a week ago:

```ts
import { DeadLetters, Permits } from "@helico-tech/cicada/actors";

const builders = Permits("builders");
await cicada.create(builders, { capacity: 2, maxWaiting: 100 }); // a pool that exists stays as it is
await cicada.send(builders, "Resize", { capacity: 4 }); // "Resize" and its payload are checked

const permits: Permits.State | null = await cicada.state(builders);
for (const request of permits?.waiting ?? []) {
  console.log(request.to, "waits since", request.since ?? "before an upgrade");
}

const letters = DeadLetters("_");
await cicada.create(letters, {});
const weekAgo = new Date(Date.now() - 7 * 24 * 3_600_000).toISOString();
await cicada.send(letters, "DiscardAll", { before: weekAgo }); // without a payload it clears all
```

The names are those of Rust: `Batcher`, `Container`, `DeadLetters`, `Debouncer`, `Event`, `HeartbeatWatch`, `JobGraph`,
`NodeDownMonitor`, `Permits`, `Placement`, `RateLimiter`, `Scheduler`, `Supervisor`, `ToolInbox` and `Topic`. Each has
its types beside it, such as `Permits.State` and `Permits.Messages`. The types are those of the package's version, so
use the version that your nodes run. To wait for a permit inside a flow, use [`takePermit`](#take-a-permit-or-a-place).

## Write an actor in TypeScript

A worker runs actors that you write in TypeScript. It asks a node for turns over HTTP, runs your handler and reports
how it ended. The node keeps the states and the messages, and to every other program such an actor is like one in Rust.
You need no Rust of your own: any node will do.

An actor type has a name, a state, messages and a handler. This one has a second message and a refusal.
`defineActor`, `t` and `Worker` are imported as in the worker above:

```ts
import { PermanentFailure } from "@helico-tech/cicada/worker";

const tally = defineActor({
  type: "tally",
  state: t.object({ count: t.int() }),
  createOnSend: { count: 0 },
  messages: {
    Add: t.object({ amount: t.int() }),
    Take: t.object({ amount: t.int() }),
  },
  handle(turn, message) {
    const change = message.type === "Add" ? message.payload.amount : -message.payload.amount;
    if (turn.state.count + change < 0) throw new PermanentFailure("there is not enough");
    turn.state.count += change;
  },
});

const shutdown = new AbortController();
process.once("SIGTERM", () => shutdown.abort());

const worker = new Worker({
  server: "http://127.0.0.1:8080",
  token: process.env.CICADA_TOKEN,
  actors: [tally],
});
await worker.run(shutdown.signal);
```

`createOnSend` is optional: with it, the first message to a tally creates it with this state. Without it, a message to
an actor that does not exist is refused, and you [create](core.md#create-an-actor) each one first. It is part of the
contract, so [raise the version](#change-the-state-or-the-messages) when you add, change or remove it.

[`t`](#describe-the-state-and-the-messages) describes the state and each message. The node checks every create and every
send over HTTP with it; what a turn sends and creates is [checked elsewhere](#who-checks-a-value). In your handler
`message.type` tells you what `message.payload` is.

**While you develop**, run the node with [`dev`](app.md#start-a-node-while-you-develop), which needs no token, and let
Node start the worker again after each change, in another terminal:

```console
$ myapp dev
$ node --watch worker.ts
```

Add a field to the state and save. The worker starts with the new schemas, and the node takes them without a higher
`version`. It logs:

```text
WARN Type tally: the contract changed at version 1 and replaces the registered one (sha256:… by sha256:…). A stored …
```

A stored state that does not fit the new schema fails its turn: make a new field
[`t.optional`](#describe-the-state-and-the-messages), or start the node with `dev --reset`. Raise the
[`version`](#change-the-state-or-the-messages) before the change goes to a node that runs with `serve`.

The token needs the [scope](app.md#authentication) `worker`; an `operator` token works too. It may be
[limited to the types](app.md#limit-a-worker-token-to-types) that your worker runs and calls. A worker has a random id.
Set `owner` when you [pin](core.md#pin-an-actor-to-an-executor) actors to it: an id that stays the same when the worker
starts again, and that no other worker has. To see which workers are up and what they run, use
[`cicada-server get workers`](../operations.md#worker-list), or ask from code. The worker tells the node its host name,
its runtime (`node 26.15.1` or `bun 1.5.0`), its Cicada version and its `concurrency` by itself. `label` and
`appVersion` are yours to set:

```ts
const scans = new Worker({
  server: "http://127.0.0.1:8080",
  token: process.env.CICADA_TOKEN,
  actors: [tally],
  owner: "vm-1",
  label: "scans",
  appVersion: "2.1",
  concurrency: 4,
});

const seen = await cicada.workers.get("vm-1"); // null until it has asked for work
if (seen) {
  console.log(seen.about?.label, seen.about?.runtime, `${seen.runningTurns} of ${seen.about?.concurrency}`);
  for (const turn of seen.turns) console.log(turn.actor, turn.startedAt);
}
```

`about` is `null` for a worker of an older version. The node writes it at most every 10 seconds.

`tally.ref(key)` is a reference for the [client](#typed-actors) that knows the state and the messages. To create actors
when the program starts, call `worker.register()` first. The node knows the type from then on:

```ts
await worker.register();
// Creates the tally "shop", then adds. "Add" and its payload are checked by the compiler
await cicada.send(tally.ref("shop"), "Add", { amount: 5 });
```

### Describe the state and the messages

| `t` | The value in your handler |
| --- | --- |
| `t.string()`, `t.boolean()`, `t.number()` | `string`, `boolean`, `number` |
| `t.int()` | `number`: an integer that it holds exactly, so at most 2^53 - 1 |
| `t.int32()`, `t.uint32()` | `number`: an `i32` or a `u32` in Rust |
| `t.int64()`, `t.uint64()` | `bigint`, small values too: an `i64` or a `u64` in Rust |
| `t.object({ name: … })` | An object. `t.object({})` is for a message without fields |
| `t.optional(…)` | A field of an object that may be absent. It may not be `null` |
| `t.nullable(…)` | The value, or `null` |
| `t.array(…)`, `t.record(…)` | A list; an object with any names, whose values are all of one kind |
| `t.enum(["open", "paid"])`, `t.literal("a")` | One of these texts; exactly this text, number, boolean or `null` |
| `t.union("by", { card: { token: t.string() }, cash: {} })` | `{ by: "card", token }` or `{ by: "cash" }` |
| `t.json()` | Any JSON, as `unknown` |

`Infer` gives you the type of a definition:

```ts
import type { Infer } from "@helico-tech/cicada/worker";

const line = t.object({ sku: t.string(), count: t.int(), note: t.optional(t.string()) });
type Line = Infer<typeof line>; // { sku: string; count: number; note?: string }

const tea: Line = { sku: "tea", count: 2 };
```

- An object may have fields that your definition does not name: a sender may know more, and an earlier version of the
  actor may have saved more. They are dropped when the value is read. A state keeps them in the store as long as your
  handlers change nothing, and loses them when a handler saves a change.
- A state or a message that does not fit fails the message without a retry. The error says where:
  `items: 0: count: expected …`.
- The order of the fields, values and variants does not matter: moving lines does not change the
  [contract](#change-the-state-or-the-messages).
- Over HTTP a node refuses an integer out of range.
- A reference from `ref` has the type `number | bigint` for an integer of 64 bits, because the client reads a small one
  as a `number`; see [Large integers](#large-integers).

`t` has no ranges, patterns or recursive types. For those, give a pair of your own, for a whole value or inside a
definition: `schema` is the JSON Schema that the node checks, and `parse` gives the value or throws. What `parse` gives
must survive JSON: a change that your handler makes in a `Map`, for example, is lost without an error. Inside a
definition the schema must not have a `$ref`. Use such a pair too for a type that Rust registers as well. `t` never
writes the exact schema of a Rust type, so copy the schemas from its [contract](core.md#the-contract-of-a-type).

```ts
import type { Codec } from "@helico-tech/cicada/worker";

const percent: Codec<number> = {
  schema: { type: "integer", minimum: 0, maximum: 100 },
  parse(input) {
    if (typeof input !== "number" || !(input >= 0 && input <= 100)) throw new Error("expected 0 to 100");
    return input;
  },
};
const discount = t.object({ code: t.string(), off: percent });
```

### What a turn can do

`turn.state` is the state. Change it in place, or assign a new one. What it is when the handler returns is saved, if it
is not the same as before.

| On `turn` | What it does |
| --- | --- |
| `state` | Read and change the state |
| `actor`, `message` | The address of this actor; the message with its `id`, `headers`, `attempt`, `from` and more |
| `now` | The time of the store when the turn started, a `Date` |
| `send(to, type, payload, options)` | Sends to another actor, and gives the id. The [options](#send) are those of the client |
| `sendSelf(type, payload, options)` | Sends to this actor. With a `delay` it is a timer |
| `cancel(id)` | Cancels a waiting message of this actor, such as a timer |
| `create(actor, state, options)` | Creates an actor. One that exists stays as it is. The options are `labels` and `pinnedTo` |
| `createChild(actor, state, options)` | The same, but the new actor goes away together with this one |
| `watch(target)`, `watchExisting(actor)`, `unwatch(target)` | See [below](#watch-other-actors) |
| `pause(actor)`, `resume(actor)`, `purge(actor)`, `delete(actor)` | [Control](core.md#control-effects) another actor |
| `stop()` | Deletes this actor and its children when the turn ends |
| `signal` | Aborts when the handler must end now |
| `owner` | The id of the worker |

An actor is a reference such as `tally.ref("shop")`, `{ type, key }` or an address. With a reference the compiler checks
the message and the state. With the other two [nothing does](#who-checks-a-value), so use them for actors that you have
no definition of.

```ts
const receipt = defineActor({
  type: "receipt",
  state: t.object({ sent: t.boolean() }),
  messages: { Mail: t.object({ to: t.string() }) },
  handle(turn) {
    turn.state.sent = true;
  },
});

const order = defineActor({
  type: "order",
  state: t.object({ status: t.enum(["open", "paid", "expired"]) }),
  messages: { Open: t.object({}), Pay: t.object({ mail: t.string() }), Expire: t.object({}) },
  handle(turn, message) {
    const timer = `${turn.actor}/expire`;
    if (message.type === "Open") {
      turn.sendSelf("Expire", {}, { delay: "1h", id: timer });
    } else if (message.type === "Pay") {
      if (turn.state.status !== "open") throw new PermanentFailure(`the order is ${turn.state.status}`);
      turn.state.status = "paid";
      turn.cancel(timer);
      turn.createChild(receipt.ref(turn.message.id), { sent: false });
      turn.send(receipt.ref(turn.message.id), "Mail", { to: message.payload.mail });
    } else {
      turn.state.status = "expired";
    }
  },
});
```

All of it happens together once the handler has returned, or not at all. After an error the state is as before and
nothing is sent. The message then fails, unless a [retry policy](core.md#retry) asks for another run. Give the type one
when its handler is safe to run twice:

```ts
const mailer = defineActor({
  type: "mailer",
  state: t.object({}),
  messages: { Welcome: t.object({ to: t.string() }) },
  retry: { maxAttempts: 5, backoff: { kind: "exponential", initial: "1s", max: "1m" } },
  async handle(turn, message) {
    const body = JSON.stringify({ to: message.payload.to, key: turn.message.id });
    const answer = await fetch("https://mail.example/send", { method: "POST", body, signal: turn.signal });
    if (!answer.ok) throw new Error(`the mail server answered ${answer.status}`);
  },
});
```

It counts for each message whose sender gave no `retry`, and can change without a new `version`. Throw a
`PermanentFailure` when a retry has no use.

The calls copy the value you give, so you can change and use the object again. A call that cannot be done throws a
`PermanentFailure` at once: a `NaN`, `undefined`, a wrong address, a second create of an actor with another pin, or a
value that does not fit the definition of its target. The message then fails without a retry, as a retry would meet the
same value and repeat your calls to other services. Catch the error if the turn can go on without that call. What only
the node can see shows after the handler has returned: a send to an actor that does not exist fails the message
too, unless its type has a [first state](core.md#create-an-actor), and so does a create of a type that nobody
registered.

A handler can run more than once for one message, for example when the worker is killed. So give `turn.message.id` to a
service that must do something once. To read other actors, use the [client](#the-calls) in the handler.

### Who checks a value

The compiler sees a text in place of a number, but not a fraction in a `t.int()`. Who checks that depends on the way the
value goes:

| A state or a message | Checked by | One that does not fit |
| --- | --- | --- |
| Over HTTP, by the client or another program | The node | Is refused: an `InvalidError` |
| In a turn, to `tally.ref("shop")` or with `sendSelf` | The call | Throws a `PermanentFailure`, also for a name that is no message |
| In a turn, to a [generated reference](#typed-actors), `{ type, key }` or an address | Nobody before the receiver | Is sent or saved. The message fails at the receiver, and an actor created with a wrong state fails every message |

### Watch other actors

An actor that [watches](core.md#watches) gets the messages `Failed` and `Stopped`. Add them with `...notifications`:

```ts
import { notifications } from "@helico-tech/cicada/worker";

const guard = defineActor({
  type: "guard",
  state: t.object({ problems: t.array(t.string()) }),
  messages: { ...notifications, Guard: t.object({ actor: t.string() }) },
  handle(turn, message) {
    if (message.type === "Guard") turn.watch(message.payload.actor);
    else if (message.type === "Failed") turn.state.problems.push(`${message.payload.actor}: ${message.payload.error}`);
    else turn.state.problems.push(`${message.payload.actor} is gone: ${message.payload.cause}`);
  },
});
```

`watch` takes an actor, the start of type names such as `billing`, or `*`. The last two give only a `Failed`, never a
`Stopped`. `watchExisting` takes an actor, and sends a `Stopped` when that actor does not exist. Without
`...notifications` both throw.

### Test a turn

`testTurn` runs your handler once, without a node, and gives what it did:

```ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { testTurn } from "@helico-tech/cicada/testing";

test("a payment sends a receipt", async () => {
  const pay = { type: "Pay", payload: { mail: "jan@example.com" }, id: "m1" } as const;
  const result = await testTurn(order, { state: { status: "open" }, message: pay, key: "7" });
  assert.deepEqual(result.state, { status: "paid" });
  assert.deepEqual(result.cancelled, ["order/7/expire"]);
  assert.partialDeepStrictEqual(result.sent, [{ to: "receipt/m1", type: "Mail", payload: { to: "jan@example.com" } }]);

  const late = testTurn(order, { state: { status: "expired" }, message: pay });
  await assert.rejects(late, { message: "the order is expired", retryable: false });
});
```

- The result has `state`, `stopped`, `sent`, `created`, `cancelled`, `watches` and `controls`. After a `stop()`, which
  saves no state, `state` is the one before the turn.
- A handler that fails rejects with a `TurnFailed`. `retryable` is `false` for a `PermanentFailure` and for a value that
  does not fit, and `cause` is what was thrown.
- `message` also takes `id`, `from`, `headers`, `attempt` and the other fields of `turn.message`. You can set `key`,
  `now`, `owner` and `signal` as well.
- There is no node, so nothing says that an actor you send to does not exist, and nothing is tried again. A value for a
  target without a definition is not checked, as in a [real turn](#who-checks-a-value).

### Many turns at once

A worker runs up to 16 turns at once, so a handler that waits a minute for another service does not hold up the other
actors. One actor never has two turns at once: its messages wait for each other. Set `concurrency` to run more or fewer:
`new Worker({ …, concurrency: 50 })`.

All handlers of a worker share one thread. They run side by side while they wait, for example for a `fetch`. While one
computes, all others stand still, and no lease of the worker is renewed. A turn that is held up for longer than its
lease is thrown away, and runs again. So do long computations in a
[worker thread](https://nodejs.org/api/worker_threads.html) or in another process.

### Long turns, and stopping

The worker holds a lease on the actor and renews it while your handler waits for something. JavaScript cannot stop a
handler from outside, so a long one must look at `turn.signal`. Pass the signal on, and what waits throws when it
aborts:

```ts
import { setTimeout as sleep } from "node:timers/promises";

const report = defineActor({
  type: "report",
  state: t.object({ runs: t.int() }),
  messages: { Make: t.object({ year: t.int() }) },
  async handle(turn, message) {
    const { year } = message.payload;
    await fetch(`https://reports.internal/${year}`, { method: "POST", signal: turn.signal });
    await sleep(60_000, undefined, { signal: turn.signal });
    turn.state.runs++;
  },
});
```

| The signal aborts because | What happens to the message |
| --- | --- |
| The worker stops, and the handler took longer than `shutdownGracePeriodMs` | It runs again, on another worker or on this one when it is back. A handler that still returns is reported |
| An operator cancelled it | It ends as `cancelled`, also when the worker stops or the time is over meanwhile |
| The handler takes longer than `maxTurnMs` | It fails as a timeout. It is tried again by its retry policy or the type's, unless the handler returned |
| The lease was lost, for example because the node was away too long | Nothing is reported, and it runs again |

- After the abort a handler has `cancelTimeoutMs` to end. One that goes on is left alone, and its message runs again
  when the lease is over.
- A handler that ignores its signal can still run when the same worker starts the actor's next turn, for example after
  a lost lease. What it still does on its `turn` is dropped, but its calls to other services are not. For a flow
  [it waits](#when-a-turn-of-a-flow-is-interrupted).
- The worker reports the whole state in one request. A node takes 1 MiB at most; for larger states raise
  `serve --max-body`.

When the signal of `run` aborts, the worker stops:

1. It takes no new turns. The handlers that run have 30 seconds to end, and their turns are reported as always. When
   the last one has ended, `run` returns.
2. After those 30 seconds the signals of the other handlers abort. Each has `cancelTimeoutMs` to end, and its message
   runs again elsewhere.

With the default settings a stop takes 45 seconds at most: 30 for the handlers, 5 for those that were interrupted, and
10 to give their turns back to a node that does not answer. `docker stop` kills after 10 seconds, so allow more with
`docker stop -t 50`, or set a shorter `shutdownGracePeriodMs`. With 0 the signals abort at once. When the worker is
killed, the messages of its turns run again once their leases are over.

| Setting of `new Worker(…)` | Default | What it does |
| --- | --- | --- |
| `concurrency` | 16 | How many turns run at once |
| `pollIntervalMs` | 500 | The longest pause before it asks again when it got fewer turns than it has places for |
| `maxTurnMs` | 900,000 | The longest time a handler may take |
| `shutdownGracePeriodMs` | 30,000 | The time the running handlers have to end at a stop, before their signals abort |
| `cancelTimeoutMs` | 5,000 | The time a handler has to end after its signal aborted |
| `log` | `console.error` | Told of failed handlers, turns that are given up, a node that is away and an error that ends `run` |

`run` goes on while the node is away. It throws when going on has no use, for example for a refused token. Its turns
end first, as at a stop, which can take 45 seconds; `log` gets the error at once.

### Change the state or the messages

The first registration of a type fixes its contract: the schemas of its state and messages, and `createOnSend`. On a
node that runs with `serve`, a worker with other schemas does not start, and its error names the type. When your new
handler still reads the old states and messages, raise the version: `defineActor({ type: "tally", version: 2, … })`. The
new contract then replaces the old one, and `run` of a worker with the old one throws. Otherwise use another name.
[Changing a contract](../operations.md#changing-a-contract) has the rules.

## Write a flow in TypeScript

A flow is a job in steps that goes on where it was after a crash, a restart or a week. You write it as one `async`
function. This one makes an account, waits a minute, waits for a person and sends a mail:

```ts
import { defineFlow } from "@helico-tech/cicada/flow";

async function call(path: string, key: string, body: object, signal?: AbortSignal): Promise<{ id: string }> {
  const headers = { "content-type": "application/json", "idempotency-key": key };
  const init = { method: "POST", headers, body: JSON.stringify(body), signal: signal ?? null };
  const answer = await fetch(`https://accounts.internal/${path}`, init);
  if (!answer.ok) throw new Error(`${path} answered ${answer.status}`);
  return (await answer.json()) as { id: string };
}

const signUp = defineFlow({
  type: "flows.sign-up",
  input: t.object({ email: t.string() }),
  output: t.object({ account: t.string() }),
  signals: { approval: t.object({ by: t.string() }) },
  async run(step, { email }) {
    const account = await step.run("create-account", (key, signal) => call("accounts", key, { email }, signal));
    await step.sleep("cool-off", "1m");
    const approval = await step.signal("approval", t.object({ by: t.string() }), { timeout: "7d" });
    if (!approval) throw new PermanentFailure("nobody approved in time");
    await step.run("welcome", (key, signal) => call("mails", key, { email, approvedBy: approval.by }, signal));
    return { account: account.id };
  },
});
```

Give it to a worker in `flows`, beside your `actors`. Then create a run with its input, and send it `Continue`:

```ts
const flowWorker = new Worker({ server: "http://127.0.0.1:8080", token: process.env.CICADA_TOKEN, flows: [signUp] });
await flowWorker.register();
const flowsRunning = flowWorker.run(shutdown.signal);

const jan = signUp.ref("jan");
await cicada.create(jan, signUp.initial({ email: "jan@example.com" }));
await cicada.send(jan, "Continue");

await cicada.send(jan, "Signal", { name: "approval", value: { by: "ann" } });
const ended = await cicada.waitState(jan, run => run.endedAt != null, { timeoutMs: 120_000 });
console.log(ended?.status, ended?.output); // done { account: "…" }
await flowsRunning;
```

From a client, [`cicada.flow`](#run-a-flow-from-a-client) does these calls for you. `signals` lists the signals that a
caller may send and the type of each value, so that the compiler checks a signal there. Stop the worker during the minute
and start it again: the account is not made twice. The state of the run holds a
journal with the result of each step. The function runs again from its start for each new step. A step in the journal
gives its result at once, and the first one that is not in it does its work.

A flow in TypeScript has the state and the messages of [a flow in Rust](actors.md#flows), and follows the same rules.
Each can ask for a run of the other.

### The steps

The first argument is the id of the step. Each id is used once in a flow, but a signal of one name can be awaited more
than once.

| On `step` | What it does |
| --- | --- |
| `run(id, call, { retry, as })` | Calls `call(key, signal)` and saves what it gives |
| `all(id, [call, …], { retry })` | Runs up to 100 calls side by side and gives their results as a list |
| `sleep(id, time)` | Waits, also while no worker runs |
| `signal(name, codec, { timeout })` | Waits for a [signal](actors.md#signals-waiting-for-a-person) from outside |
| `send(id, to, type, payload, options)` | Sends a message to an actor |
| `request(id, to, type, reply => payload, codec, options)` | Sends a message that an actor [answers](#ask-an-actor-or-another-flow) |
| `requestFlow(id, flow, key, input, options)` | Starts [another flow](#ask-an-actor-or-another-flow) |
| `wait(id, request, { timeout })` | Waits for the answer. `waitAll` waits for a list, `waitFirst` for one of a list |
| `actor`, `mayHaveRun`, `replaying` | The address of the run; whether the next step [may have run before](actors.md#find-or-create-in-another-system); whether the next step comes from the journal |

- A wait with a `timeout` gives `undefined` when the time is over.
- `key` is the same each time a step is called for this run. A step can run twice, for example when the worker is killed
  before the result is saved. Give the key to the service, so that it does the work once.
- Results are saved as JSON. The types say what comes back: a `Date` is a text, and a call that gave nothing gives
  `null`. Use `as` with a codec to check a result or to get a `bigint`.
- Every new step is a turn of its own, with two requests to the node, and the whole journal is reported each time. A
  journal has at most 1,000 entries, and a report 1 MiB at most (`serve --max-body`). Save an id, not a file.

### What may stand between the steps

The code between the steps runs again in every turn. It must come to the same steps in the same order each time:

| Between steps | Instead |
| --- | --- |
| Compute, branch and loop on the input and on what the steps gave | This is fine |
| `Date.now()`, `Math.random()`, `crypto.randomUUID()` | Take it in a step: `await step.run("id", () => crypto.randomUUID())` |
| `fetch`, a database, `cicada.send` | Do it in a step. Outside one it is done again in every turn, and can answer something else each time |
| `setTimeout` | `step.sleep` |
| Write a log line | Only `if (!step.replaying)`, or it is written in every turn |

A run whose steps do not match its journal fails its turn, and the reason names both: change the ids or the order of
steps only for a flow without open runs, or use a new type name. A new step at the end is safe.

**One step at a time.** Await each step before you call the next one. Work side by side goes into `step.all`:

```ts
const sizes = defineFlow({
  type: "flows.sizes",
  input: t.object({ files: t.array(t.string()) }),
  output: t.number(),
  async run(step, { files }) {
    const measure = (file: string) => async (_key: string, signal: AbortSignal) => {
      const answer = await fetch(file, { signal });
      return (await answer.bytes()).length;
    };
    const lengths = await step.all("measure", files.map(measure));
    return lengths.reduce((sum, length) => sum + length, 0);
  },
});
```

A forgotten `await`, or `Promise.all` or `Promise.race` over steps, fails the turn before anything is called:

```text
the flow calls step `welcome` while step `create-account` still runs: await each step before the next one, and use
step.all for work side by side
```

The same goes for a step in the call of another step, and for a step that failed and that nobody awaited. None of these
ends the worker. A promise of your own does: when it is rejected and nobody awaits it, Node ends the process, and the
turn runs again in the next one. A forgotten `await` before a function of your own that calls steps is such a promise,
so let a linter look for them, such as `no-floating-promises` of typescript-eslint.

Bun ends the process for such a promise too, but not while a top-level `await` is pending, such as the
`await worker.run(…)` of this guide. It then prints the error and goes on, and the process exits with 1 after a clean
stop. For the behaviour of Node, add this at the top of the file of your worker:

```ts
process.on("unhandledRejection", error => {
  console.error(error);
  process.exit(1);
});
```

For a deadline use the `timeout` of a wait, or the `signal` of a call. Fix the code, start the worker again and send the
run a `Continue`: it goes on with what it has saved.

**No `finally` and no `using` across a step.** A new step ends the turn, and the code after its `await` does not run in
that turn. At `await step.sleep("cool-off", "1m")` nothing waits in memory for a minute: the code is dropped, and a
later turn starts again from the top. So a `finally` around a step does not run when the turn ends there, and what
`using` holds is not released. Open and close such a thing within one step, and undo the work of a run in
[`onCancel`](#cancel-and-clean-up).

### Errors and retries

A call that throws is tried again with the `retry` of the step, else that of the flow, else 7 times in about a minute.
A `PermanentFailure` is not tried again. The last error is saved, and your `await` throws it as a `StepError`. Catch it,
and the flow goes on:

```ts
import { StepError } from "@helico-tech/cicada/flow";

const charge = defineFlow({
  type: "flows.charge",
  input: t.object({ order: t.string() }),
  retry: { maxAttempts: 5, backoff: { kind: "fixed", delay: "10s" } },
  keep: "30d",
  async run(step, { order }) {
    try {
      const once = { retry: { maxAttempts: 1, backoff: { kind: "fixed", delay: "1s" } } } as const;
      await step.run("charge", (key, signal) => call("charges", key, { order }, signal), once);
    } catch (error) {
      if (!(error instanceof StepError)) throw error;
      await step.run("tell", key => call("mails", key, { order, problem: error.message }));
    }
  },
});
```

- A `StepError` that you do not catch, or that is the `cause` of what you throw, ends the run as `failed`, with its text
  in `failure`. `step` is the id of the step, and `permanent` tells a `PermanentFailure` from a last attempt.
- Another error of the code between the steps is tried again with the policy of the flow, and then ends the run.
- After a fix, `cicada.send(charge.ref(key), "Retry")` runs a failed run again [from where it
  failed](actors.md#retry-a-failed-run).
- A mistake that no retry can solve does not end the run, but fails its turn: a step that does not match the journal, or
  a value that JSON cannot hold. The error is in the outcome of its `Continue`. After a fix, send `Continue`.
- With `keep` a run deletes itself that long after its end. When an actor started it and waits for the outcome, the time
  counts from when the outcome was sent. A run that a flow asked for never deletes itself: as a child it goes with that
  flow, and with `child: false` it stays until you [delete it](actors.md#removing-ended-runs). Without `keep` every run
  stays until you delete it.

### Ask an actor or another flow

An actor answers a request with `sendReply`. Give its message a field with the codec `replyTo` for the address:

```ts
import { replyTo, sendReply } from "@helico-tech/cicada/flow";

const reviewer = defineActor({
  type: "reviewer",
  state: t.object({ seen: t.int() }),
  messages: { Review: t.object({ order: t.string(), reply: replyTo }) },
  handle(turn, { payload }) {
    turn.state.seen++;
    sendReply(turn, payload.reply, { ok: true });
  },
});

const ship = defineFlow({
  type: "flows.ship",
  input: t.object({ order: t.string() }),
  output: t.string(),
  async run(step, { order }) {
    const desk = reviewer.ref("ann");
    const verdict = t.object({ ok: t.boolean() });
    const create = { seen: 0 };
    const asked = await step.request("ask", desk, "Review", reply => ({ order, reply }), verdict, { create });
    const review = await step.wait("reviewed", asked, { timeout: "2d" });
    if (!review?.ok) throw new PermanentFailure("the review was refused");

    const payment = await step.requestFlow("charge", charge, order, { order });
    const end = await step.wait("charged", payment);
    if (end.type === "FlowFailed") throw new PermanentFailure(`the charge failed: ${end.reason}`);
    const label = await step.run("label", (key, signal) => call("labels", key, { order }, signal));
    return label.id;
  },
  async onCancel(cleanup, { order }) {
    await cleanup.cancelFlow("charge", charge, "1m");
    const label = cleanup.mainKey("label");
    await cleanup.run("void-label", (key, signal) => call("labels/void", key, { order, label }, signal));
  },
});
```

- `sendReply` can also come in a later turn: save `payload.reply` in the state of the actor.
- `create` and `child` make the actor first, with this state. A `child` is deleted together with the run. With one of
  them, `labels` and `pinnedTo` are allowed too.
- `requestFlow` starts a child under this key. With `child: false` the run is one of its own. The answer is how it
  ended: `FlowDone` with the `output`, `FlowCancelled` or `FlowFailed` with the `reason`.
- For a flow in Rust, or one in another program, its types are enough:
  `{ type: "verify", input: t.string(), output: t.uint32() }`.
- With `onCancel: { type: "Stop" }` in the options of a request, the actor gets that message when the run is cancelled,
  or fails, before the answer came.

### Run a container

`step.container` runs a container on the node and gives its end. TypeScript never talks to Docker: the ready-made job
`cicada.container` does, so the node must host it, such as [the stock server](server.md) with its Docker socket.

```ts
import { succeeded } from "@helico-tech/cicada/flow";

const scan = defineFlow({
  type: "flows.scan",
  input: t.object({ repo: t.string() }),
  output: t.string(),
  async run(step, { repo }) {
    const end = await step.container("scan", { image: "ghcr.io/acme/scan:1", cmd: ["scan", repo], timeout: "10m" });
    if (!succeeded(end)) throw new PermanentFailure(`the scan failed: ${end.reason}`);
    return end.logs;
  },
});
```

- **Every end is a result,** also a program that exits with 1, an image that the node does not allow, and a timeout.
  The end has `outcome` (`exited`, `failed`, `timedOut` or `stopped`), the exit `code` (`null` when there is none), a
  `reason`, the tail of the output in `logs`, and for a failure its `kind`. `succeeded(end)` is true for an exit with 0.
- **The run is `ContainerRun`:** `image`, and as you need them `cmd`, `entrypoint`, `env`, `workdir`, `user`,
  `cpuMillis`, `memoryBytes`, `timeout` and `outputs`. It is saved in the store and shown to whoever may read actors, so
  **put no secret in it**. A container that needs secrets, mounts or networks is a job of your own in Rust.
- **`outputs: "/out"` keeps files.** The files of that folder, or that one file, are stored when the container ends, at
  most 1,000 files and 64 MiB. `end.outputs` says how many, and
  [`containers.files`](#download-the-files-of-a-container-job) reads them. The node must [keep logs and
  files](server.md#keep-logs-and-files).
- **It runs once,** also when the worker stops meanwhile: the next turn goes on watching the same container.
- **A cancel stops it.** When the run is cancelled, or fails, while the container works, the container is stopped and
  removed before your `onCancel` starts. You write nothing for it. A run that is deleted runs no cleanup, and leaves its
  container to the node's orphan watch.
- **The id is at most 93 characters.** A longer one is a permanent `StepError` of your code, as in Rust: catch it, or
  the run fails and its cleanup runs. Nothing is saved or sent for it.
- **What the step saves.** The request `scan`, which makes the container's actor `cicada.container/<run key>-scan-<random>`
  as a child of the run, and the wait `scan:wait`. The container's name is the node's prefix and that key.

### Take a permit or a place

A run can wait its turn at a pool: `takePermit` asks a `cicada.permits` pool for one permit, and `takePlace` asks a
`cicada.placement` pool for a place on a node with every one of your needs. The pool must exist. Each is one call that
waits, without a deadline, for the pool's one answer:

```ts
const deploy = defineFlow({
  type: "flows.deploy",
  input: t.object({ app: t.string() }),
  output: t.string(),
  async run(step, { app }) {
    const permit = await step.takePermit("permit", "deploys");
    if (permit.kind !== "granted") throw new PermanentFailure(`no permit: ${permit.kind}`);
    const place = await step.takePlace("place", "runners", ["docker", "gpu"]);
    if (place.kind !== "granted") throw new PermanentFailure(`no place: ${place.kind}`);
    const done = await step.run("deploy", key => call("deploys", key, { app, node: place.node }));
    await step.release("place");
    await step.release("permit");
    return done.id;
  },
  async onCancel(cleanup) {
    await cleanup.giveBack("place");
    await cleanup.giveBack("permit");
  },
});
```

- **The answer is data.** A permit is `granted` with its `grant` number, `refused` when the queue is full, or
  `cancelled`. A place is `granted` with the `node` to pin your work to, `refused` with a `reason`, `cancelled`, or
  `gone` when its node was declared gone. It is never `queued`: the run waits.
- **`release(id)` gives it back,** with the id of the take. It sends the `Release` when the answer was `granted`, and
  nothing otherwise, so you may call it on every path.
- **`giveBack(id)` is for `onCancel`.** It looks at the main journal alone. It does nothing when the run did not reach
  the take or released it. It releases a grant. For a request that has no answer yet it withdraws it, waits for the
  pool's answer, and releases a grant that crossed the withdrawal.
- **A grant that nobody wants goes back by itself.** When the pool answers a request that the run did not make, or one
  that it already got `cancelled` for, the run sends the `Release`.
- **The ids are at most 92 characters.** The steps save `permit`, `permit:wait`, `permit:cancel` and `permit:release`,
  and send each message with up to 7 attempts over 63 seconds, as the steps in Rust do.
- **At most 32 needs,** each of 1 to 100 characters. They are sorted, and each counts once. Needs that do not fit are a
  permanent `StepError` of your code, as a bad container id is: the run fails and its cleanup gives back what it took.

### Flows in Rust and in TypeScript

A flow in TypeScript can start a flow in Rust as its child, and the other way round. Both write the same state and
messages, so a node cannot tell their runs apart. The types of the other flow are all you need:

```ts
import type { FlowInterface } from "@helico-tech/cicada/flow";

const verify: FlowInterface<string, number> = { type: "delivery.verify", input: t.string(), output: t.int() };

const delivery = defineFlow({
  type: "flows.delivery",
  input: t.object({ build: t.string() }),
  output: t.string(),
  async run(step, { build }) {
    const asked = await step.requestFlow("verify", verify, `${build}-verify`, build);
    const end = await step.wait("verified", asked);
    if (end.type !== "FlowDone") throw new PermanentFailure(`the check ended ${end.type}`);
    return `${build}: ${end.output} checks`;
  },
});
```

`delivery.verify` is a flow in Rust. The worker that hosts it must be running, and its type registered, before the
child is created. For a flow that `cicada-ts gen` wrote, give the constant it made.

The other way round, a flow in Rust names the type of the flow in TypeScript with a `Flow` that nothing hosts, and asks
for it as for any child:

```rust,ignore
struct Verify; // runs in a TypeScript worker: `type: "delivery.verify"`, input a string, output a number

impl Flow for Verify {
    const TYPE: &'static str = "delivery.verify";
    type Input = String;
    type Output = u32;
    async fn run(&self, _step: &mut Step, _build: String) -> Result<u32, HandlerError> {
        Err(HandlerError::permanent("this flow runs in the TypeScript worker"))
    }
}

let run = FlowRun::<Verify>::named("b1-verify");
let request = step.request_flow::<Verify>("verify", Target::child(&run, &FlowState::new(build))).await?;
```

The input and the output must fit the schemas of the TypeScript flow, which the node checks when it creates the child.

### Cancel and clean up

`cicada.send(ship.ref("7"), "Cancel")` stops a run. `onCancel` then runs, as it does after a failure, and undoes what
the flow did. It is a flow of its own with the same steps, and its own ids. It also sees the flow:

| On `cleanup` | What it gives |
| --- | --- |
| `failure` | Why the flow failed; `undefined` when it was cancelled |
| `mainResult(id, codec)` | The result of a step of the flow, or `undefined` |
| `mainKey(id)` | The key of a step of the flow, to undo a call that may have been done |
| `mainRequest(id, codec)`, `mainReply(request)` | A request of the flow; whether it is `open`, `closed` or `replied` |
| `cancelFlow(id, flow, time)` | Cancels a flow that this one started, and waits for its end |
| `giveBack(id)` | Gives back the permit or the place that a `takePermit` or `takePlace` of the flow took, as [above](#take-a-permit-or-a-place) |

A step that was interrupted may have done its work and left no result. So undo by `mainKey`, and not only when
`mainResult` has a value.

### When a turn of a flow is interrupted

The `signal` of a call aborts in the cases of [Long turns, and stopping](#long-turns-and-stopping): the worker stops,
the lease is lost, or the turn takes longer than `maxTurnMs`. Pass it on to `fetch`. An error after that does not count
as a failure of the step, and the step is called again later with the same key.

The signal also aborts when the turn fails while a call runs, for example because a second step was called beside it.
The call then has `cancelTimeoutMs` to end before the worker reports the failure.

A call that ignores its signal can go on after its turn has ended. This worker then starts no second turn of the same
run until the call has ended, and goes on with the other runs. Another worker may run it.

## Run a flow from a client

A program that does not host a flow can still start a run of it, signal it, cancel it, retry it and wait for its end. The
flow may be written in TypeScript or in Rust, and hosted by a worker of either. The node must serve the
[routes of flow runs](http.md#flow-runs-over-http), which a host adds with `App::routes(cicada::actors::flow_routes)`.
A node without them answers with a `NotFoundError`.

`cicada.flow(flow, key)` is a handle for one run. It sends nothing until you call it:

```ts
const run = cicada.flow(signUp, "ann");

await run.start({ email: "ann@example.com" });
await run.signal("approval", { by: "bob" }); // kept until the flow waits for it
const end = await run.result({ timeoutMs: 180_000 });
if (end.status === "done") console.log(end.output.account);
```

`signUp` is the flow of [the section above](#write-a-flow-in-typescript), whose run waits a minute before it takes the
signal; the run `ann` is a new one, as `jan` of that section has ended. The compiler checks the input and the value of
each signal against it: `run.start({ mail: "jan@example.com" })` and `run.signal("approvel", …)` do not compile. A flow
without a `signals` list takes any name and any value.

| Call | What it does |
| --- | --- |
| `start(input, { labels })` | Starts the run. The node checks the input against the registered contract: a misfit is an `InvalidError` and nothing is created. The labels are to [find the run by](#list-and-count-the-runs). Gives `{ run, created }`. |
| `get({ include })` | The run as it is: `status`, `output`, `failure`, what it is `waiting` for, and [why it is `stuck`](#see-why-a-run-does-not-go-on). `include` adds its `"input"`, its `"steps"`, or the steps with their `"results"`. `null` when it does not exist. |
| `signal(name, value, { id })` | Sends a signal that a wait of the flow asks for. A `ConflictError` when the run has ended. |
| `cancel()` | Cancels the run; its cleanup runs and it ends as `cancelled`. A run that has ended is left alone. |
| `retry()` | Runs a failed run again from the step where it failed, or moves a stuck run on. A `ConflictError` when the run is neither, or cannot be retried. Gives `{ id, deliverAt, retries }`. |
| `result({ timeoutMs, signal })` | Waits for the end: `{ status: "done", output }`, `{ status: "cancelled" }` or `{ status: "failed", reason }`. |

- **A start is safe to repeat.** A run that exists goes on as it is, `created` is `false` and its first input stays. A
  start after a lost answer attaches to the run, and a start from another process too.
- **`result` has a deadline,** 30 seconds unless you give `timeoutMs`. When it passes you get a `WaitTimeoutError`, with
  the run as it was read last in `last`; the run itself goes on. It reads one last time when the time is over, and a node
  that does not answer that read holds the error up by 2 seconds at most. A failed run is an answer, not an error. While
  the node cannot be reached the wait goes on. A run that does not exist is a `NotFoundError`.
- **Wait for a retry.** After `retry()` of the same handle, `result()` waits for the end of that retry, and you never get
  the failure from before it. When the run is deleted and started again under its key, by you or by another process,
  `result()` gives the end of the new run. Another handle passes the `retries` of the answer: `result({ retries: 1 })`.
  A run that ended with fewer retries is then not an end. Leave it out for a new run, which starts at 0.
- **A signal and a cancel are safe to repeat** as well: a signal has an id, which the client makes if you give none, and
  a node delivers it once. A `retry` is not repeated by the client, as a second one counts again.
- **Tokens.** These routes take a `worker` token, so a service that starts runs and reads their end needs no more. A
  `read` token is enough to read a run.

For a flow in Rust, or one in another program, `cicada-ts gen` writes what is needed: a constant with the types of its
input and output. The signals of such a flow take any name and value, as its contract does not list them:

```ts
import { flowsSignUpFlow } from "./cicada.gen.ts";

const signing = cicada.flow(flowsSignUpFlow, "jan");
await signing.start({ user: "jan" }); // checked against the input of the flow
const signed = await signing.result();
```

A flow that you only know by its name is `cicada.flow({ type: "flows.sign-up" }, "jan")`, with any input and any signal.
The types of the answers are in `wire`: `wire.FlowRunView` is what `get()` gives.

### List and count the runs

`cicada.flows` finds runs of every flow, the ones that started last first. The node keeps that list when its host adds
[`FlowRuns`](actors.md#list-the-runs), as `cicada-server` does. This prints the sign-ups that failed in the last day, and
how many are at work:

```ts
const yesterday = new Date(Date.now() - 86_400_000);
for await (const failed of cicada.flows.list({ type: "flows.sign-up", status: "failed", endedSince: yesterday })) {
  console.log(failed.key, failed.failure);
}

const { total, complete } = await cicada.flows.stats({ type: "flows.sign-up" });
console.log(total.running, complete);
```

| Call | What it gives |
| --- | --- |
| `flows.list(filter)` | The runs as a [listing](#the-calls): loop over all, or read one `page()`. The filters are those of [`GET /flows`](http.md#list-and-count-runs); `type` and `status` take one value or several |
| `flows.stats(filter)` | The number of runs by status, in `total` and per flow in `types`; it takes no `status`, `parent`, `endedSince` or `endedUntil` |
| `flows.types()` | Every registered flow with the JSON Schema of its input |
| `flows.retry(selection)`, `flows.cancel(selection)` | `{ affected, more, complete }`: [retries or cancels many runs](#retry-or-cancel-many-runs) |

`complete` of a page and of the counts is `false` while the node still builds the list, so runs may be missing. A run in
the list has no `output`: read it with `cicada.flow({ type: failed.type }, failed.key).get()`. A node without the list
answers with a `NotFoundError`. `list` and `stats` need a `read` token; `types` takes a `worker` token too.

### Retry or cancel many runs

After a bug that failed many runs, deploy the fix and retry them with a filter. This takes the sign-ups that failed
since the incident began, a thousand at a time:

```ts
const incident = new Date("2026-01-07T09:00:00Z");
const failedSignUps = { prefix: "flows.sign-up/", endedSince: incident, endedUntil: new Date() };
let sentAgain = await cicada.flows.retry(failedSignUps);
while (sentAgain.more) sentAgain = await cicada.flows.retry(failedSignUps);

// The runs of one tenant, and one run by its address. Each cleans up and is then cancelled.
await cicada.flows.cancel({ prefix: "flows.sign-up/", labels: { tenant: "acme" } });
await cicada.flows.cancel({ runs: ["flows.sign-up/user-42"] });
```

A selection has `runs`, at most 1000, or a filter: `prefix`, `labels`, `stuck`, and for a retry `endedSince` and
`endedUntil`. `stuck` needs `prefix` or `labels` beside it. As in the
[bulk calls on messages](#look-at-the-node-and-act-on-it), a filter that is `undefined` or `null` is a `TypeError`. So
is a label that is no text, such as `{ tenant: tenants[id] }` for an unknown `id`, and `labels` that are a `Map`; `list`
and `stats` refuse those too.

**Give `endedUntil` when you loop**, and take it once, before the loop. A run that fails again is a failed run again.
The time leaves it out, so that the loop reaches the older runs and ends. Without it the loop may never end while the
cause is not mended. `stuck` and `runs` take no such time.

After 5 seconds a call stops at the next run that it could ask, with `more: true`. Runs that it skips do not stop it, so
a call that finds few can take longer. A `cancel` with a filter skips a run whose last cancel failed, so a loop on it
ends too: mend the code, then use `bulkRetry` on the failed messages, or `cancel` with `runs`. `complete` is `false`
while the node still builds the list, so that the filter missed runs: call again later. Runs that cannot be retried are
skipped, and calling again does not ask a run twice ([the rules](http.md#cancel-or-retry-many-runs)). Both need an
`operator` token.

### See why a run does not go on

A run can stop without an end: its turn took too long, or a deploy changed the ids of its steps. It then says `running`,
and nothing will run it again. The node calls such a run stuck. This prints why each one is, with the last step it
finished, and moves it on:

```ts
for await (const { type, key, stuck } of cicada.flows.list({ stuck: true })) {
  const run = cicada.flow({ type }, key);
  const last = (await run.get({ include: "steps" }))?.steps?.at(-1);
  console.log(key, stuck?.reason, stuck?.error, last?.id);
  await run.retry();
}
```

Fix the cause first, or the run is stuck again. The guide of actors has
[the reasons, and what is not stuck](actors.md#find-a-stuck-run-and-move-it-on); the HTTP guide has
[the fields of a step](http.md#flow-runs-over-http).

## List the container jobs

`cicada.containers` finds container jobs of every type, the ones that were created last first, also those of a worker in
Rust. `cicada-server` keeps the list; another host [adds it](containers.md#see-container-jobs-over-http). This prints
the jobs that failed in the last day, and why the newest of them did:

```ts
const dayAgo = new Date(Date.now() - 86_400_000);
const failures = cicada.containers.list({ status: ["failed", "timedOut"], createdSince: dayAgo });
for await (const job of failures) console.log(job.address, job.code, job.startedAt, job.endedAt);

const [newest] = (await failures.page()).items;
const job = newest && (await cicada.containers.get(newest.address));
if (job) console.log(job.end?.reason, job.end?.logs, job.log.source);
```

| Call | What it gives |
| --- | --- |
| `containers.list(filter)` | The jobs as a [listing](#the-calls): loop over all, or read one `page()`. The filters are `type`, `status`, `prefix`, `labels`, `createdSince` and `createdUntil`; `type` and `status` take one value or several |
| `containers.get(job)` | One job with its end and where the node reads its log, or `null` when there is none |
| `containers.log(job, { cursor, tail, limit })` | One page of [its log](#follow-the-log-of-a-container-job), or `null` when there is no such job and nothing is stored of its log |
| `containers.followLog(job, { cursor, tail, signal })` | The lines of its log, and each new one until the job has ended |
| `containers.files(job)` | [The files](#download-the-files-of-a-container-job) that it left, or `null` when there is no such job and nothing is stored of it |
| `containers.download(job, path, { signal })` | One of them, or `null` when it is not there |

The guide of containers says what [each status and each source of the log](containers.md#see-container-jobs-over-http)
means. The request of a job is in neither answer, as its environment can hold tokens. But `end` of one job can quote a
part of it, such as the image, a program or a path on the host, in the words of Docker or of the job. `complete` of a
page is `false` while the node still builds the list. A node without the list answers with a `NotFoundError`. `list`,
`files` and `download` need a `read` token; `get`, `log` and `followLog` take a `worker` token too.

### Follow the log of a container job

`followLog` gives the lines so far, then each new one, and ends when the job has ended:

```ts
for await (const line of cicada.containers.followLog("cicada.container/build-42", { tail: 100 })) {
  console.log(line.time, line.stream, line.text);
}
```

- **It connects again by itself**, after the last line that it gave, so no line is lost or comes twice, also when
  another node answers. The first connection throws what is wrong, such as a `NotFoundError` when there is no such job.
  After it, a node that is away is waited for: end the reading with a `break` or a `signal`. A line that Docker stamped
  more than a second before the lines around it is missed after a new connection. After a `tail`, and where the stored
  lines end, a line stamped in an earlier second than the first line read there is missed too, also without a new
  connection.
- **`tail`** starts that many lines before the end, at most 1000. Without it the log comes from its first line.
- **To go on later**, keep the `position` of the last line and give it as `cursor`. It holds on every node.
- **`stream`, `time` and `position` are `null`** when only the tail in the job's end is left.
- How the job ended is what the generator returns, which `for await` leaves out: read `containers.get(job)` after it.

`log` gives one page, for a script that does not wait. Its `next` is the `cursor` of the page after it:

```ts
let page = await cicada.containers.log("cicada.container/build-42");
while (page) {
  for (const line of page.items) console.log(line.text);
  page = page.next ? await cicada.containers.log("cicada.container/build-42", { cursor: page.next }) : null;
}
```

[The guide of containers](containers.md#read-the-log-of-a-job) says where a node reads a log, and what `cut` means.

### Download the files of a container job

`files` lists what a job left in the output store of the node, and `download` opens one file:

```ts
const files = await cicada.containers.files("ci.build/main");
for (const file of files?.items ?? []) console.log(file.path, file.size);

const summary = await cicada.containers.download("ci.build/main", "/out/summary.txt");
if (summary) console.log(await summary.text());
```

`download` gives the `Response` of `fetch` with its body unread: take `text()`, `json()` or `arrayBuffer()`. A large
file goes to the disk as it comes:

```ts
import { createWriteStream } from "node:fs";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const patch = await cicada.containers.download("ci.build/main", "/out/changes/changes.patch");
if (patch?.body) await pipeline(Readable.fromWeb(patch.body), createWriteStream("changes.patch"));
```

- **The files are stored when the job ends.** `complete` of the list is `false` before that. `stored` is `false` when no
  files of the job are kept, as on a node without an output store
  ([`cicada-server` has one](server.md#keep-logs-and-files) in its image).
- **Reading a file that breaks off throws**, so what you read to the end is whole.
- **`timeoutMs` of the client** is the time until the file starts. End a download that takes too long with a `signal`.
- **The files come from the program in the container.** Do not put one into a page as it is.

[The guide of containers](containers.md#download-the-files-of-a-job) says how a job keeps files, and who can read them.

## Run an agent

`cicada.agentRun(key)` is the run `key` of [the stock server's agent runs](server.md#run-agents). It is a
[flow run](#run-a-flow-from-a-client) of the type `cicada.agent-run`, so `start`, `get`, `cancel` and `result` are as
there, with four calls more for what the agent does. The app needs a token of `calls=cicada.agent-run`; the node needs no
catalog and no Docker for these calls, as a runner that has them hosts the type.

```ts
const agent = cicada.agentRun("agent-42");
await agent.start({
  author: { id: "app" },
  spec: { image: "scanner", prompt: "", harness: { kind: "command", argv: ["scan", "/in"] } },
});

for await (const event of agent.transcript()) {
  if (event.kind === "progress") console.log(event.text);
}

const finished = await agent.result({ timeoutMs: 600_000 });
if (finished.status === "done" && finished.output.outcome === "completed") {
  const report = await agent.download("report.json"); // a path below /out, one of agent.files()
  console.log(await report?.text());
}
await cicada.agentRun("agent-43").stop(); // its result is a RunEnd with the outcome "stopped"
```

| Call | What it does |
| --- | --- |
| `transcript({ from, signal })` | The events of the run so far, then each new one, until the run has ended |
| `files()` | The files that the agent left below `/out`, or `null` when there is no such run. `complete` is `false` until the agent has ended |
| `download(path, { signal })` | One of them as the `Response` of `fetch`, or `null` when it is not there |
| `stop({ timeoutMs, signal })` | Tells the agent to stop; the run then ends with the outcome `stopped`, its files and its costs |

To know how the transcript ended, read it with `next()`:

```ts
const events = cicada.agentRun("agent-44").transcript();
for (let next = await events.next(); ; next = await events.next()) {
  if (next.done) {
    console.log(next.value?.cut ? "events are missing" : "all events read");
    break;
  }
  console.log(next.value.seq, next.value.kind);
}
```

- **`transcript` connects again by itself,** after the last event that it gave, so none is lost or comes twice, also when
  the node restarts or another one answers. The first connection throws what is wrong, such as a `NotFoundError` when the
  run does not exist. After it a node that is away is waited for: end the reading with a `break` or a `signal`.
- **It ends with the run.** The generator returns `{ cut }`, which `for await` leaves out: read it with `next()`.
  `cut` is `true` when events are missing, such as when the node does not read the folder of the runner: [a run over
  HTTP](agents.md#a-run-over-http) says when.
- **An event of a kind that your version does not know** reaches you as the agent wrote it, and the loop goes on. It is
  an `UnknownEvent`: test `kind` with `switch` and the fields of each known kind have their own types, and a
  misspelled kind does not compile. Read the kind of an unknown one with `String(event.kind)`.
- **`cut` of one event** is a different thing: its `text`, `input` or `output` is cut to the start of its text, as the
  container's log has it. The whole event is in `transcript.jsonl`, which `files()` lists.
- **The events come some seconds late** from a node that does not hold the container, and without `delta`s.
- **`stop` repeats a `409` for 30 seconds.** A run that has not asked for its container, as while it waits for a runner,
  has nothing to stop. The error after `timeoutMs` names `cancel()`, which ends such a run `cancelled`, without a
  `RunEnd`. A run that has ended is left alone.
- **A run uses the models that it names.** `harness: { kind: "claudeCode", model: "claude-opus-5-5", models:
  ["claude-haiku-5-5"] }` lets its subagents use Claude Haiku. Without `models` they use the run's own model. The
  catalog of the runner [must have each of them](agents.md#the-models-of-a-run).
- **Look at `countsIncomplete` before you add up costs.** `output.llm?.costNanoUsd` is what the run cost at the LLM, in
  billionths of a dollar. With `countsIncomplete: true` it cost at least that, and perhaps more
  ([how a run ends](agents.md#how-a-run-ends)).
- **A transcript can have no `thought` events**: a catalog may [keep none](agents.md#keep-no-thoughts).
- **A stop does not undo what the agent did** before it. Read the end of the run with `result` for its files and costs.
- **The files come from the agent.** Do not put one into a page as it is.

`RunRequest`, `RunSpec` and `RunEnd` are the types of the input and of `finished.output`, and `TranscriptEvent` that of an
event. A host that names its runs with a type of its own uses `cicada.flow` and the routes of [the HTTP
guide](http.md) instead.

## Test a flow, and run a node in a test

Two helpers in `@helico-tech/cicada/testing` test what you wrote: `testFlow` runs a flow without a node, and
`startDevNode` starts a real one. For one turn of an actor see [Test a turn](#test-a-turn).

### Run a flow without a node

`testFlow` runs the real engine, one turn at a time as a node does, on a clock that your test moves. The code of the
flow runs again from its start for each step, so replay is part of the test. You script what each step gives, and the
flow calls nothing else:

```ts
import { testFlow } from "@helico-tech/cicada/testing";

test("a person approves, and the welcome mail needs a second try", async () => {
  const run = testFlow(signUp, { input: { email: "ann@example.com" } });
  run.step("create-account").returns({ id: "acct-1" });
  await run.advance("1m");
  run.signal("approval", { by: "bob" });
  run.step("welcome").fails("smtp down").thenReturns({ id: "mail-1" });

  const end = await run.result();
  assert.deepEqual(end, { status: "done", output: { account: "acct-1" } });
  assert.equal(run.calls("welcome").length, 2);
});
```

`signUp` is the flow of [Write a flow in TypeScript](#write-a-flow-in-typescript). The compiler checks the input and the
value of each signal against it.

| On the run | What it does |
| --- | --- |
| `step(id)` | What the calls of the step `id` give. `returns(value)` and `fails(error)` add one outcome each, `thenReturns` and `thenFails` read better in a chain. The first call gets the first outcome and the last one stays for every call after it. For `step.all("fan", …)` the ids are `fan:0`, `fan:1`, … |
| `calls(id)` | The calls that the step got so far, each with its `key` and its `result` or `error` |
| `signal(name, value)`, `cancel()` | Send the run a signal, or cancel it. It is taken by the next `advance` or `result` |
| `advance(time)` | Moves the clock on, and runs each turn that falls due, at its own time. With no time it runs what is due now |
| `result()` | Runs what is due and gives `{ status: "done", output }`, `{ status: "cancelled" }` or `{ status: "failed", reason }` |
| `waitingFor` | What the run waits for: a `sleep`, a `signal`, a `reply` or a `retry`; `null` when it ended or nothing is due |
| `state`, `now`, `sent`, `created`, `log` | The state of the run as a node keeps it, the clock, what the run sent and created, and what the engine logged |

- **Nothing runs before the first `advance` or `result`.** A sleep that the clock does not reach keeps the run waiting:
  `advance("30s")` on a one-minute sleep leaves `waitingFor` at that sleep.
- **`result()` does not move the clock past a sleep or a wait.** It does wait out the pause before a step is tried again.
  When the run is still waiting for something else, `result()` rejects with a `FlowNotEnded` that names it, such as
  `waits for the sleep "cool-off" until …: advance the clock`.
- **A step that you did not script fails the test.** `advance` or `result` rejects with an `UnscriptedStep` that names the
  step. A step that is saved in the journal is not called again, so only the steps that the run reaches need a script.
- **A step that fails is tried again as its retry policy says**, with the key it had. The flow's default policy is 7
  attempts. A `PermanentFailure` is not tried again.
- **A mistake in the code of the flow is tried again, as a node does.** A `TypeError` in the flow, or a step with no
  policy of its own that fails, fails the turn, and the message is tried again after the pause of the flow's retry policy.
  `advance` does not reject: when the attempts are over, `result()` gives `{ status: "failed", reason }`. `log` has each
  failed turn with what was thrown and its trace, so read it when a run fails and you do not know why. A turn that cannot
  be tried again rejects with a `TurnFailed`, as with `testTurn`.
- **No real time passes within a turn.** The clock is the one you move: `advance("30s")` after a step failed with a
  pause of 30 s runs the new try, and a sleep after it ends exactly its time later.
- A request to an actor or to another flow stays in `sent`. [Script it too](#script-a-container-a-pool-or-another-flow)
  to answer it; a request that you did not script waits, and `FlowNotEnded` names the step to script.

#### Script a container, a pool or another flow

A step that asks another actor is scripted by its id, as a step of code is: `testFlow` answers it with a `Reply` from the
actor that was asked, as that actor would, after the turn that sent the request.

```ts
test("a deploy takes a permit and a place, and gives both back", async () => {
  const run = testFlow(deploy, { input: { app: "shop" } });
  run.step("permit").returns({ kind: "granted", grant: 3 });
  run.step("place").returns({ kind: "granted", grant: 1, node: "mac-1" });
  run.step("deploy").returns({ id: "d-1" });
  assert.deepEqual(await run.result(), { status: "done", output: "d-1" });
  assert.deepEqual(run.sent.map(send => send.type), ["AcquireWithReply", "AskWithReply", "Release", "Release"]);
});
```

| The step | `returns(value)` is |
| --- | --- |
| `container` | The end. `{ code: 0, logs: "hello\n" }` is an exit with 0; add `outcome` for another end, such as `{ outcome: "timedOut" }` |
| `takePermit`, `takePlace` | The answer, such as `{ kind: "granted", grant: 3 }`. The pool and the request are filled in |
| `requestFlow` | The output of the child, which the flow gets as `FlowDone`. `fails("why")` is a child that fails with that reason |
| `request` | The reply, as the actor would send it |

A cancel works too: `run.cancel()` runs the cleanup, so `giveBack` and the stop of a container show in `sent`. Script the
container's end after the cancel, as the node would answer it, with `run.step("scan").returns({ outcome: "stopped" })`.
`calls(id)` has the reply that was sent. `fails(…)` on any other request is an error of the test, as a reply is data.

### Start a node in a test

`startDevNode` runs `cicada-server dev` on a free port with a store in a new temporary folder, and gives you the node when
`GET /ready` answers. Use it for what a fake cannot show: a worker against a real node, the schemas that a node checks, or
a client call end to end.

```ts
import { startDevNode } from "@helico-tech/cicada/testing";

test("a tally counts on a real node", async () => {
  await using node = await startDevNode();
  const client = new Cicada(node.url);
  const tallyWorker = new Worker({ server: node.url, actors: [tally] });
  await tallyWorker.register();
  const stopWorker = new AbortController();
  const running = tallyWorker.run(stopWorker.signal);

  await client.send(tally.ref("shop"), "Add", { amount: 5 });
  assert.deepEqual(await client.waitState(tally.ref("shop"), s => s.count === 5), { count: 5 });
  stopWorker.abort();
  await running;
});
```

- **The binary** is the one in `CICADA_SERVER_BIN`, else `cicada-server` on the `PATH`. Build it with
  `cargo build -p cicada-server` and set `CICADA_SERVER_BIN` to `target/debug/cicada-server`. Pass `bin` to use another.
  A path with a slash, such as `target/debug/cicada-server`, is read from the working folder of your test. Without a
  binary the call rejects and says so.
- **It stops the node.** `await using` does it at the end of the block; without it call `await node.stop()`, for example
  in `t.after(…)`. `stop()` sends SIGTERM, waits for the end and removes the folder of the node (`node.dir`). A test
  process that ends without it takes the node and its folder away too, also when it is stopped with SIGINT, SIGTERM or
  SIGHUP: it then ends as that signal ends it, unless your program has a listener of its own for it, which decides.
  Not so in a test file of `bun test` that imports `bun:test`: Bun fires no exit event there, so the node and its folder
  stay. Use `await using`, or `stop()` in `afterEach` or `afterAll`. Files that import `node:test` are not affected.
- **What can leave the node and its folder:** SIGKILL, and a start in a worker thread. No signal arrives in a worker
  thread, and nothing runs in it when the main thread ends the process or the thread. Call `stop()` there, or start the
  node in the main thread.
- **The settings are its own.** The `CICADA_` variables of your process do not reach the node. Give it `env`, such as
  `{ CICADA_CONTAINER_IMAGES: "alpine:3" }`. `timeoutMs` is how long the start may take, 30 seconds by default.
- **It is a `dev` node:** no tokens, and a changed contract replaces the stored one. It is for tests, not for production.

## Run it on Bun

The package runs on Bun 1.5.0 or later as it does on Node 26 or later: the same files. Bun runs TypeScript as it is,
so a worker needs no build:

```sh
bun add https://github.com/helico-tech/cicada.rs/releases/download/vX.Y.Z/cicada-typescript-vX.Y.Z.tgz
bun worker.ts
```

The worker tells the node `bun 1.5.0` as its runtime instead of `node 26.15.1`. To restart it after each change, use
`bun --watch worker.ts`.

To ship a worker as one file, with Bun and the package in it, compile it. The file needs no Node, no Bun and no
`node_modules` where it runs:

```sh
bun build --compile --target bun-linux-x64 --outfile worker worker.ts
CICADA_SERVER=http://node:8080 CICADA_TOKEN=… ./worker
```

Leave out `--target` to build for the machine you work on. The targets of Linux are `bun-linux-x64` and
`bun-linux-arm64`, and `bun-linux-x64-musl` and `bun-linux-arm64-musl` for Alpine. The file is large, over 100 MB,
as it holds Bun. A worker that is killed in the middle of a flow goes on where it was when it starts again, as one on
Node does. The [tests](#test-a-flow-and-run-a-node-in-a-test) work on Bun too: run them with `bun test`, which stops a
test after 5 seconds unless you give `--timeout 60000`.

Four things differ from Node:

- **Bun runs at most 256 HTTP requests of `fetch` at once in a process,** and the others wait. The calls that your
  handlers and steps make with `fetch` and the streams that you open with the client (`changes`, the log of a container, the transcript of an agent run)
  all count, one place each. The worker's own calls do not: on Bun it sends them through `node:http`, so a lease is
  renewed and a turn is reported while 256 slow calls of yours are open. Your own calls still wait behind each other,
  so a step that makes many slow calls takes longer than on Node, and a stream waits for a place when 256 are in use. To
  raise the limit, set `BUN_CONFIG_MAX_HTTP_REQUESTS=2000` in the environment of the process. A client that you start
  in your own program, next to the worker, and that sends to the same node has the same limit.
- **The worker's own calls read the proxy variables more strictly than Bun's `fetch`.** They take the proxy of
  `HTTP_PROXY` and `HTTPS_PROXY` only as a whole URL, such as `http://proxy:3128`: without `http://` it is ignored, and
  so is `ALL_PROXY`. In `NO_PROXY` write the exact host (`node.example.com`), or `.example.com` or `*.example.com` for
  the hosts below a domain. A range such as `10.0.0.0/8` does not work, and `example.com` does not cover
  `node.example.com`: Bun's `fetch` then goes straight to the node, but the worker's calls go to the proxy, with the
  token. For Bun's own rules, give the worker Bun's `fetch`, with `HttpTurnSource` of `@helico-tech/cicada/worker`:
  `new Worker({ source: new HttpTurnSource(url, { token, fetch }), actors })`. Its calls then count for the limit of 256.
  A `fetch` that you put in the place of the global one before you make the worker, such as that of a tracer, is used
  for the worker's calls without this option, as on Node. They then count for the limit too.
- **A rejected promise that nobody awaits does not end the program while a top-level `await` is pending,** such as
  `await worker.run(…)`. Without one it does, as on Node.
  [The guide above](#what-may-stand-between-the-steps) has the handler that gives Node's behaviour.
- **`startDevNode` leaves its node in a test file that imports `bun:test`,** unless the test stops it: see
  [Start a node in a test](#start-a-node-in-a-test).

The package itself uses no API of Bun: it is one source for both. A worker that you write may use `Bun.serve` or
`bun:sqlite`, and then it runs on Bun alone.

## Limits

What the package does not do, and where it stops, in one place:

- **Node 26 or later or Bun 1.5.0 or later, ES modules only.** There is no CommonJS build, no support for Deno, and
  the package has no dependencies.
- **No browsers.** A node sends no CORS headers, and its tokens are for operators and workers: a token in a page is
  open to everyone who reads the page. Call the node from a server of your own.
- **Large integers.** An integer beyond 2^53 is a `bigint` in states, payloads and rows, so such a field has the type
  `number | bigint`. See [Large integers](#large-integers).
- **A request body is 1 MiB** by default (`serve --max-body`), else the node answers 413. A worker reports a whole turn in
  one body: the state and every message that the turn sends. Keep states small, and save an id, not a file.
- **A journal has at most 1,000 entries,** and its report 1 MiB at most. A flow that loops without end, or that
  collects a large result, runs into it: end the run and start another from the last result.
- **A leased turn is short work on the node's data.** All that a handler does to the state and to other actors happens
  when it returns, so it cannot read what it has just sent, and an error undoes all of it but its calls to other
  services. It may run twice. It cannot be stopped from outside: after `maxTurnMs` its `turn.signal` aborts, and a
  handler that ignores the signal runs on. To read other actors, use the [client](#the-calls). See
  [What a turn can do](#what-a-turn-can-do) and [Long turns, and stopping](#long-turns-and-stopping).
- **Each step of a flow is two HTTP calls,** the lease of its turn and the report of it, and the whole journal goes with
  the report. A flow is for steps that take seconds or more, not for a loop over a thousand items: put those in one
  step, or in [`step.all`](#the-steps), which holds up to 100 calls.
- **A flow's code runs again for every step,** so it stays free of the clock, of random numbers and of calls outside a
  step. See [What may stand between the steps](#what-may-stand-between-the-steps).
