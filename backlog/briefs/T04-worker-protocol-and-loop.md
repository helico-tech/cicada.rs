# T04 — The worker: protocol, loop and the referee

Source: ADR 0108. It comes after T01. It is a port of a prototype, brought up to date and judged by the referee.

## What exists

The branch `t3/typescript-worker-protocol` (one commit, built against 0.29.0) holds `typescript/worker/`:
`src/canonical.ts` (canonical JSON and the contract hash), `src/protocol.ts` (the wire types, `HttpTurnSource`,
JSON with large integers, the classes of a status code), `src/worker.ts` (`defineActor`, `Worker`, the lease loop),
tests in `test/*.test.mjs` and `scripts/conformance.mjs`. Read it with
`git show "t3/typescript-worker-protocol:typescript/worker/src/worker.ts"`. Its notes say 210 tests passed then;
nobody has run them since.

What judges a worker: the rules W1 to W12 in `docs/worker-rules.md`; the five files in `fixtures/`; the referee
`cicada-conformance` and `docs/how-to/test-a-worker.md`.

## Change

1. Bring the three sources into `typescript/src/worker/` as the entry `@helico-tech/cicada/worker`. Share with the
   client what both need (JSON with large integers, problem documents, `fetch` with its rules) so that it exists
   once. Turn the tests into `test/*.test.ts`.
2. Bring it up to date. The lease bodies have since gained an optional `labels` on creates; check everything else
   against `fixtures/leases.json`, `crates/cicada/src/api/leases` and `docs/openapi.json`, and name what you found.
   Where the wire types of T01 describe a body, use them.
3. The fixtures as tests: `canonical.json`, `contracts.json`, `leases.json`, `status.json` and `worker.json`, read
   from `../fixtures`, each case a test.
4. The conformance app in `typescript/conformance/`: the type `conformance.probe` as `fixtures/worker.json`
   describes it, registered with the contract text as it is, with the start-up steps, so that W12 applies. It reads
   `CICADA_SERVER`, `CICADA_TOKEN` and `CICADA_NODE_ID` and ends on `SIGTERM`.
5. The referee in the gate: `scripts/ci/typescript.sh` runs
   `cicada-conformance --command 'node typescript/conformance/main.ts' --report <file>` and fails unless every rule
   passes. Look at `crates/cicada-conformance/tests/app_worker.rs` for how the Rust worker is run through it.
6. `docs/guide/typescript.md` gets the worker's section, and `docs/how-to/test-a-worker.md` names the TypeScript
   worker as a second passing example.

Keep the prototype's way of defining an actor for now (`defineActor` with a schema and a parse function for the
state and each message): T05 puts the schema builder on top.

## Done when

- [ ] Every case of the five fixture files passes as a test.
- [ ] The referee's report shows W1 to W12 passed for the TypeScript worker. Put the summary in your report.
- [ ] A worker written with the package runs against a real node: the counter of the prototype's `example/`, as a
      live test that skips without `CICADA_SERVER`.
- [ ] `bash scripts/ci/typescript.sh` passes, with the referee in it.

## Check

```sh
bash scripts/ci/typescript.sh
cargo test -p cicada --test fixtures
cargo test -p cicada-conformance --test app_worker
```

## Out of scope

Flows: T06. A new way to define actors: T05.
