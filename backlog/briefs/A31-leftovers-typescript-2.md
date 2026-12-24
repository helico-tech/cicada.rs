# A31 — Small leftovers: TypeScript, second part

Source: the builder and the reviewer of A25, 2026-12-24. Line numbers are those of the day: search for the text.

## Change

1. `typescript/test/worker.test.ts:689`, the test of 100 turns at most in one request: when its assertion fails, the
   worker is never stopped and its timers keep the process alive; it hung for 3 minutes. Stop the worker in `t.after`,
   or use the test's clock. Look for the same in the other tests of that file.
2. `typescript/src/gen.ts:39`: `intrinsic` belongs in `RESERVED_TYPES`; a definition of that name does not compile.
3. `typescript/src/events.ts` replaces invalid UTF-8 in the change stream, while `Http.request` refuses it since A25. The
   same rule for both.
4. `docs/guide/typescript.md:149` and the doc comment of `sendAndWait`: when the signal aborts during a send that itself
   fails, the call throws the error of the send, not the reason of the signal.
5. `typescript/src/worker/worker.ts:223`: after a wrong batch the worker gives the leases back before it throws, so when
   the node hangs, its log line comes only after the time limit of that request. Log first.

## Done when

- [x] Each point is done, or the report says why not.
- [x] A test for 2, 3 and 5.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

New features of the client or the worker.
