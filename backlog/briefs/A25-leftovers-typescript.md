# A25 — Small leftovers: TypeScript

Source: the notes of the reviewers, 2026-12-24, split from A19 so that they can be done beside other tasks; the numbers
are those of A19. Each is a sentence, a comment or a few lines. Line numbers are those of the day: search for the text.

## Change

22. `.gitignore`: the `.tgz` that `npm pack` leaves in `typescript/`.
23. `typescript/test/client.test.ts`, near `:434`: the bound of 2,500 ms on a hanging wait leaves 440 ms on a busy
    machine; 2,900 still catches a missing limit.
24. `docs/guide/typescript.md` and the doc comment of `sendAndWait`: `signal` does not end a send under way, and an abort
    after it throws without the message id. The settings table gives the bounds of `timeoutMs`.
29. `typescript/src/gen.ts:37`: `as` belongs in `RESERVED_TYPES`; a definition of that name does not compile.
30. `typescript/src/schema.ts:158`: a map of a documented union prints its closing `}` on the last variant's line.
31. `docs/guide/typescript.md`, large integers: a float that is a whole number beyond 2^53 can come back as a `bigint`
    too, although its type says `number`.
40. `typescript/src/http.ts`, `Http.request`: invalid UTF-8 in an answer is replaced; the Rust client refuses it.
41. TypeScript worker: `turn.send(undefined, ...)` from untyped code fails with "Cannot read properties of undefined";
    it must name the address. The header of `typescript/conformance/main.ts` gives the referee's command without `exec`,
    unlike the script and `docs/how-to/test-a-worker.md`. `typescript/test/worker.test.ts`: a blank line is missing
    before `test("an uncertain completion ...")`.
43. TypeScript worker, after T12. `typescript/src/worker/actor.ts`, `reasonOf`: it throws for a thrown
    `Object.create(null)` or an error whose `message` is no text, and that turn is given up without a report; it must
    end `failed`. `worker.ts`: a test for a `concurrency` above 100, where one request still asks for 100 at most. On a
    fatal error, such as a refused token, `run` says nothing until the running turns have ended, up to 45 s later: log it
    at once, as the Rust worker does. The guide: a handler that ignores its signal after a lost lease can still run when
    the same worker starts the actor's next turn.

Add what `backlog/progress.md` names under Found since for this area, when it is of this size.

## Done when

- [x] Each point is done, or the report says why not.
- [x] A test for 29, 30, 40, 41 and 43; the others change no behaviour.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Anything that needs a design or changes a contract hash.
