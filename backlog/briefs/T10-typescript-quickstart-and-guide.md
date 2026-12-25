# T10 — The TypeScript quickstart and the finished guide

Source: ADR 0108. It comes after T07, T08 and T09.

## Change

1. **`typescript/examples/quickstart/`**: one actor, one flow with a step, a sleep, a signal and a container step,
   and a script that starts the flow and awaits its result. It runs against `cicada-server dev` with three
   commands, which its README gives.
2. **`docs/guide/typescript.md`, finished**: read it top to bottom as a newcomer and make it one page that works:
   install; start a node; the client; actors; flows; testing; then the limits in one place: large integers, the
   size of a request body and of a journal, no browsers, what a leased turn cannot do, and that each step of a flow
   is two HTTP calls.
3. **The README** gets a short TypeScript section with the quickstart's flow and a link to the guide.
4. **The consumer skill** (`skills/cicada/SKILL.md`) routes an agent in a TypeScript project to the guide and the
   example; `examples/tests/skill.rs` checks the route.
5. **E2E**: the quickstart runs in the Docker suite against the stock server's image.

Take along, from the review of T07: `typescript/src/flow/engine.ts`, `#fail`: when the code ends on a `StepError` of a step
without a journal entry (an id of a container that is too long, bad needs) after it caught a failed step `w`, `failedStep`
stays unset; Rust saves `w`. Falling back to `#failedAtTheEnd()` would align them, with a test. And one line in "The id is
at most 93 characters" of `docs/guide/typescript.md` is far too long.

## Done when

- [ ] In an empty folder outside the repository, with the packed tarball installed, the quickstart runs by its
      README alone. Say in your report where you had to look elsewhere, and fix each such place.
- [ ] The E2E class passes. Name it.
- [ ] The docs and skill tests pass.

## Check

```sh
bash scripts/ci/typescript.sh
cargo test -p cicada-examples --test docs --test skill
CICADA_E2E=1 CICADA_E2E_ONLY=<the class> cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Publishing the package.
