# A36 — The gate runs the live TypeScript tests

Source: the builder of D04, 2026-12-24.

## Problem

`typescript/test/live.test.ts` drives the client and the worker against a real node. It skips unless `CICADA_SERVER` is
set, and nothing sets it: `scripts/ci/typescript.sh` runs `npm test`, which reports 8 tests as skipped at every gate.
Every other TypeScript test uses a fake `fetch`. So a change of a route that breaks the TypeScript client is only found
when a builder thinks of running the file by hand.

## Change

`scripts/ci/typescript.sh` starts a sample node (`cargo run -p cicada-sample-service -- serve`) on SQLite in a temporary
folder and on a free port, waits until its health answers, runs `npm test` with `CICADA_SERVER`, and stops the node at
the end, also after a failure. If a case needs `dev` (D04), it starts that as well.

A test that skips there fails the check: the script says which, so that a new condition cannot hide a test.

## Done when

- [x] The script runs the live tests and reports 0 skipped.
- [x] A broken route fails it: tried once by hand, with the output in the report.
- [x] No process and no folder of it is left after a pass, after a failure and after an interrupt.
- [x] It says how long the check takes before and after: 16 s before and 20 s after with everything built. The first
      run after `cargo test --workspace` also builds the sample node, about 23 s more.
- [x] The comment in `scripts/gate-policy.json` or `docs/how-to/releasing.md`, and `AGENTS.md`, say what it runs now.

## Check

```sh
bash scripts/ci/typescript.sh
python3 -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

New live tests. PostgreSQL behind the node.
