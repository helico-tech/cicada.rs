# T09 — The testing kit: a flow on scripted steps, and a dev node from a test

Source: ADR 0108. It comes after T06 and S01.

## Change

In the entry `@helico-tech/cicada/testing`:

1. **A flow in a test, without a node, on a clock the test moves.**

   ```ts
   const run = testFlow(onboarding, { input: { email: "a@example.com" } });
   run.step("create-account").returns("acct-1");
   await run.advance("1m");
   run.signal("approval", true);
   run.step("welcome").fails(new Error("smtp down")).thenReturns(undefined);
   const outcome = await run.result();
   assert.equal(outcome.output.account, "acct-1");
   assert.deepEqual(run.calls("welcome").length, 2);
   ```

   It runs the real engine, one turn at a time, as a node would: replay included. The design of the calls is yours;
   keep it close to the above.
2. **A real node from a test.**

   ```ts
   const node = await startDevNode();      // cicada-server dev, on a free port and a temporary store
   const cicada = new Cicada(node.url);
   …
   await node.stop();
   ```

   It finds the binary in `CICADA_SERVER_BIN` or on the `PATH`, waits for `/ready`, and stops the process and
   removes the store at the end, also when the test fails.
3. **`startDevNode` in the gate.** The live tests run there already: A36 made `scripts/ci/typescript.sh` start a
   sample node, `serve` and then `dev`, run the tests against it, and fail for a skipped one. Build on that script: it
   also builds `cicada-server` and sets `CICADA_SERVER_BIN`, so that the tests of `startDevNode` run and none skips.
   `test/live.test.ts` stays on the sample node, whose actors (`e2e.counter`) it uses.

Found in S01: after a clean stop of `cicada-server dev`, `dev.db-wal` and `dev.db-shm` stay beside `dev.db`; the cause is
not known. A store in a folder of its own, removed as a whole after the process has ended, leaves nothing behind.

## Done when

- [ ] Tests of `testFlow`: the example above; a sleep that is not advanced keeps the run waiting; a step that is
      not scripted fails the test with a message that names the step.
- [ ] Tests of `startDevNode`: it starts, answers, stops and leaves no process and no file behind.
- [ ] `bash scripts/ci/typescript.sh` runs the live tests and those of `startDevNode`, and passes.
- [ ] `docs/guide/typescript.md` has the section on testing.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Starting the node from the Docker image: the binary is enough for tests.
