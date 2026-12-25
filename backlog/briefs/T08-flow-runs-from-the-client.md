# T08 — Flow runs from the client

Source: ADR 0108. It comes after T02 and F02.

## Change

The client starts, awaits, signals, cancels and retries a run through the routes of F02. As a user writes it:

```ts
const run = cicada.flow(onboarding, "user-42");            // a flow definition (T06) or a generated reference
await run.start({ email: "a@example.com" });
await run.signal("approval", true);
const outcome = await run.result({ timeoutMs: 60_000 });   // done with its output, cancelled, or failed with a reason
```

- The wire types come from the OpenAPI document that F02 committed for the flow routes: add it to the `gen` script
  and to the drift test of T01.
- `cicada-ts gen` (T03) writes typed references for flows too: the input and the output type of each flow it finds
  among the contracts.
- A start of a run that exists attaches to it. `result` has a deadline and its own error for a timeout.

- Take along, found in the last review of T06: `ExecuteSettings` is not exported from `typescript/src/worker/index.ts`,
  though the exported `ActorDefinition` uses it; and the doc of `runOnce` in `typescript/src/worker/worker.ts` says "Asks
  once", but with a run that is held back it asks again.

## Done when

- [ ] Unit tests against a fake `fetch` for each call and each answer.
- [ ] A live test against a node that serves the flow routes: start, signal, result; cancel; retry of a failed run.
- [ ] A type-level test: a wrong input and a wrong signal value do not compile for a typed flow.
- [ ] `docs/guide/typescript.md` has the section.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

The flow engine: T06.
