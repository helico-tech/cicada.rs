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

- [ ] Every shared case passes in TypeScript. Name the count; it equals the Rust count.
- [ ] The flow above runs against a real node with a worker, through a restart of the worker in the middle (a live
      test): no step is called twice.
- [ ] A state written by the Rust engine (the samples in `sample-service/tests/states/flow-onboarding/`) is read
      and continued by the TypeScript engine, and the reverse is shown by a Rust test that decodes a state the
      TypeScript engine wrote (commit one such sample).
- [ ] Tests of what the cases do not reach: the types of `step` (type-level), the parked promise, the errors a user
      sees.
- [ ] The referee still passes. `docs/guide/typescript.md` has the section on flows, with what a flow's code may
      and may not do between steps.

## Check

```sh
bash scripts/ci/typescript.sh
cargo test -p cicada-actors --all-features
```

## Out of scope

Containers and pools from a flow, and flows across languages end to end: T07. Starting a run from the client: T08.
