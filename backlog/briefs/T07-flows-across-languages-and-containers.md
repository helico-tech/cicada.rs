# T07 — Containers, pools and the other language from a TypeScript flow

Source: ADR 0108, decisions 3 and 7. It comes after T06, C02 and S01.

## Change

1. **A container step.** It asks the ready-made container job of C02 on the node; TypeScript never talks to Docker.

   ```ts
   const end = await step.container("scan", { image: "alpine:3", cmd: ["echo", "hello"] });
   if (end.exitCode !== 0) throw new Error(end.reason);
   ```

   The container is stopped and removed when the run is cancelled while it waits, as `step.container` does in Rust.
   Its request and its end are typed from the job's contract (`docs/reference/contracts/`).
2. **Pool steps**: take and give back a permit and a place of the ready-made pools, as
   `crates/cicada-actors/src/flow/pools.rs` does, with the same messages.
3. **The other language.** A TypeScript flow starts a Rust flow as a child and awaits it, and a Rust flow does the
   same with a TypeScript flow.
4. **An E2E class** in `e2e/` that starts the stock server's image (S01) with a TypeScript worker, and runs: the
   container step against real Docker; a TypeScript parent with a Rust child; a Rust parent with a TypeScript child.

5. **In a test without a node.** `testFlow` of T09 scripts steps of code and answers no request, so a flow with a
   container step, a pool step, a child flow or a `step.request` waits forever in it. Let a test script those too, with
   the same calls (`run.step("scan").returns({ exitCode: 0, … })`), or one more if that cannot be.

## Done when

- [x] Tests with a fake node for the container step and the pool steps: the messages sent equal those the Rust
      steps send (compare with a recorded Rust run or with the contracts).
- [x] The E2E class passes. Name it.
- [x] A cancel while the container runs leaves no container behind (in the E2E class).
- [x] `docs/guide/typescript.md` covers the three.

## Check

```sh
bash scripts/ci/typescript.sh
CICADA_E2E=1 CICADA_E2E_ONLY=<the class> cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Agent runs from TypeScript.
