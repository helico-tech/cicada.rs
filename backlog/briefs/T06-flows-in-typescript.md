# T06 — Flows in TypeScript: the engine

Source: ADR 0108, decisions 2 and 3. This task needs a design first. It comes after T05 and F09.

## What it is

A durable flow written in TypeScript, hosted by the worker. As a user writes it (the design fixes the names):

```ts
import { defineFlow } from "@helico-tech/cicada/flow";
import { t } from "@helico-tech/cicada/worker";

export const onboarding = defineFlow({
  type: "flows.onboarding",
  input: t.object({ email: t.string() }),
  output: t.object({ account: t.string() }),
  async run(step, input) {
    const account = await step.run("create-account", (key) => accounts.create(input.email, key));
    await step.sleep("cool-off", "1m");
    const approved = await step.signal("approval", t.boolean());
    if (!approved) return { account: "" };
    await step.run("welcome", (key) => mail.welcome(input.email, key));
    return { account };
  },
});

await new Worker({ server, token, flows: [onboarding] }).run(signal);
```

## Rules it must keep

- **The same state and messages as a Rust flow**: the `FlowState` and `FlowMsg` JSON of
  `crates/cicada-actors/src/flow.rs` as they are after F03 to F07, and a contract of the same shape. A node cannot
  tell a TypeScript run from a Rust run: `cicada.flow-runs` lists it (F08), a Rust flow can start it as a child and
  await it, and it can do the same with a Rust flow.
- **It passes every shared case** of `fixtures/` that F09 wrote, with a test flow that interprets a case's program
  with the real step API, as the Rust test does.
- **The steps of the Rust engine**: run (journal, replay, the idempotency key, a retry policy per step and for the
  flow), sleep, send, request and wait (one, all, first, each with a timeout), signal, parallel calls, child flows,
  cancel with a cleanup function, and the outcome sent to whoever started the run.
- **One new step per turn, as in Rust.** A step that has to wait returns a promise that never settles, and the
  engine ends the turn. Nothing of the flow's code runs after that point until the next turn replays it. The design
  says how the engine knows the flow function is parked, and how it keeps a parked promise from holding the
  process or leaking.
- **The same refusals**: a step id used twice, a replay that does not match the journal, a journal over its cap,
  with the reasons the Rust engine gives.

- **What no case can show**, found in the review of F09: a pin or a label on a target that the send does not create fails
  for good. `docs/flow-cases.md` lists the other things that the cases leave out; add this one there.

## Done when

- [x] Every shared case passes in TypeScript. Name the count; it equals the Rust count. (387)
- [x] The flow above runs against a real node with a worker, through a restart of the worker in the middle (a live
      test): no step is called twice.
- [x] A state written by the Rust engine (the samples in `sample-service/tests/states/flow-onboarding/`) is read
      and continued by the TypeScript engine, and the reverse is shown by a Rust test that decodes a state the
      TypeScript engine wrote (commit one such sample).
- [x] Tests of what the cases do not reach: the types of `step` (type-level), the parked promise, the errors a user
      sees.
- [x] The referee still passes. `docs/guide/typescript.md` has the section on flows, with what a flow's code may
      and may not do between steps.

## Check

```sh
bash scripts/ci/typescript.sh
cargo test -p cicada-actors --all-features
```

## Out of scope

Containers and pools from a flow, and flows across languages end to end: T07. Starting a run from the client: T08.

## Design

**What a user writes.** The types below and the parked promise were tried with the compiler and with Node.

```ts
import { defineFlow, replyTo, sendReply, StepError } from "@helico-tech/cicada/flow";
import { defineActor, PermanentFailure, t, Worker } from "@helico-tech/cicada/worker";

const desk = defineActor({
  type: "desk", state: t.object({}), messages: { Review: t.object({ pull: t.int(), reply: replyTo }) },
  handle: (turn, { payload }) => void sendReply(turn, payload.reply, { ok: true }),
});
const verify = { type: "verify", input: t.string(), output: t.uint32() };          // a Rust flow: its types are enough

export const ship = defineFlow({
  type: "flows.ship", input: t.object({ pull: t.int() }), output: t.object({ sha: t.string() }),
  retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "5s" } }, keep: "30d",  // both optional, as in Rust
  async run(step, { pull }) {
    const sha = await step.run("build", (key, signal) => build(pull, key, signal));
    const [lint, size] = await step.all("checks", [key => runLint(sha, key), key => measure(sha, key)]);
    const asked = await step.request("ask", desk.ref("a"), "Review", reply => ({ pull, reply }), t.object({ ok: t.boolean() }));
    const review = await step.wait("reviewed", asked, { timeout: "2d" });           // undefined: the time was over
    const run = await step.requestFlow("verify", verify, sha, sha);                 // a child, cancelled with cancelFlow
    const end = await step.wait("verified", run);                                   // FlowDone, FlowCancelled or FlowFailed
    if (!review?.ok || end.type !== "FlowDone") throw new PermanentFailure("refused");
    try { await step.run("merge", key => merge(sha, key), { retry: patient }); }
    catch (error) { if (!(error instanceof StepError)) throw error; await step.send("tell", chat.ref("ops"), "Post", { text: error.message }); }
    return { sha };
  },
  async onCancel(cleanup) { await cleanup.run("undo", key => undo(cleanup.mainKey("build"), key)); },
});
await new Worker({ server, token, actors: [desk], flows: [ship] }).run(signal);
await cicada.create(ship.ref("7"), ship.initial({ pull: 7 }));                      // until T08 has `cicada.flow`
await cicada.send(ship.ref("7"), "Continue");
```

| On `step` | Gives |
| --- | --- |
| `run(id, call, { retry, as })`, `all(id, calls, { retry })` | What the call gave, as JSON gives it back: a `Date` is typed as a text. `as` is a codec that checks it. `all` of two calls is Rust's `both` |
| `sleep(id, time)`, `signal(name, codec, { timeout })` | Nothing; the value, or `undefined` when the time was over |
| `send(id, to, type, payload, options)` | Options: `create` or `child` with the first state, and with one of them `labels`, `pinnedTo` |
| `request(id, to, type, reply => payload, codec, options)`, `requestFlow(id, flow, key, input, options)` | A `Request`; also `onCancel: { type, payload }`; `child: false` for a run of its own |
| `wait(id, request, { timeout })`, `waitAll`, `waitFirst` (`{ index, value }`) | The reply; with a timeout `undefined` in its place |
| `actor`, `mayHaveRun`, `replaying` | The run's address, and what Rust gives under these names |

A cleanup adds `failure`, `mainKey`, `mainResult`, `mainRequest`, `mainReply` (`{ status: "open" | "closed" | "replied" }`)
and `cancelFlow(id, flow, timeout)`. A `PermanentFailure` ends a step at once, any other error is tried again. A
`StepError` that the flow passes on, as it is or as a `cause`, ends the run, as in Rust.

**How a turn ends.** A new step decides the turn: it saves its entry, or waits. The engine then has its answer from the
step, not from the flow function: it races the two, and the step's promise never settles. So no line after the `await`
runs, no `finally` either. Such a promise has no timer or socket: it does not hold the process, and the turn's frames
are collected with it (tried: 20 parked turns, none left). A call that fails after `signal` aborted is never saved as the
step's failure: the turn is given back or fails as a timeout.

**One step at a time.** Rust's borrow checker forbids two open steps; here a forgotten `await`, `Promise.all` or
`Promise.race` over steps would compile. A second step while one is open, or a return with one open, fails the turn for
good and names both. A new step waits until the flow's code stands still before it calls or sends anything, so this
shows at the first run and before any effect. `step.all` is for calls side by side.

**On the wire and in the store: nothing new.** The state and the seven messages are Rust's; the contract copies their
schemas with `baseVersion` 3, and a test compares it with the recorded contract of a Rust flow. Times keep their
microseconds. The engine is an actor of `defineActor` inside, so `ship` also works with `testTurn`. The worker logs a
failed step whose turn succeeds, as Rust does. **What breaks:** nothing; `actors` of a worker becomes optional.

**What differs from Rust.** A state is checked field by field, not across fields: no engine writes one that fails there.
A pool's grant that nobody asked for is not given back: T07. A target's type is checked when the turn commits.

**Not taken**
- Flows only in `actors`: works too, but the brief's `flows` says what is hosted.
- Throwing a special error to stop the flow: a `catch` of the user would swallow it.
- Generators (`yield* step.run`): the compiler cannot infer what a `yield` gives as well, and nobody writes them.
- Two open steps run one after the other: works for calls, but a `Promise.race` with a sleep would wait for ever.
- `"timedOut"` or `{ received }` for a wait: `undefined` is no JSON, so it is never a reply, and `??` reads well.
- `as` on `all`, a typed list of signals, a start from a turn in one call: not in the brief; `create` and `send` do it.
