# T13 — Bun is a supported runtime of the TypeScript package

Source: the owner, 2026-12-26, for a release other than that of the management API (`backlog/design/management-api/`).
The first user is a pure Bun worker on the stock server.
Do not start before the release of the management API.

## Problem

[ADR 0108](../../docs/adr/0108-a-typescript-package-in-this-repository.md) leaves Bun out of the first version.
`typescript/package.json` asks for Node 26, and nothing in the gate runs on Bun. So a change can break Bun and nobody
sees it.

It is close already. A session that builds such a worker reported this for 0.41.0 on Bun 1.5.0 (macOS, arm64). This
repository has not repeated it:

- Works against a real `cicada-server dev`: the quickstart, a worker killed in the middle of a flow, `sendAndWait`,
  `/changes`, a turn longer than its lease, a graceful stop, and `bun build --compile`. A build for linux-x64 was made,
  not run.
- `bun test` on `typescript/test`: 509 pass, 13 skip, 8 fail:
  - `worker.test.ts` expects V8's text for a circular value.
  - `testing-node.test.ts`, "a binary that is not there": the cause is not known.
  - `client.test.ts`, the pause between the tries of a send: some milliseconds early.
  - `client.test.ts`, four tests of waits that never end with the fake `fetch`. The same waits ended against a real
    server, so the harness is suspected. The cause is not known.
  - `version.test.ts`: only the place of the copy that was tested.

What the package needs from its runtime, and may differ: `AsyncLocalStorage` and `setImmediate` in
`typescript/src/flow/play.ts`, with which a flow finds out that no code is left to run; `JSON.rawJSON` and the `source`
of a reviver in `src/json.ts`; `crypto.subtle` and `Uint8Array.toHex` in `src/worker/canonical.ts`.

## Change

- Find the cause of each failing test. Fix the package where it is wrong. A test that asks for something only Node says
  asks for what both must do instead. The four waits come first: a wait that never ends would be a fault of the package.
- The gate runs the package on Bun too, in `scripts/ci/typescript.sh`: the tests, the live ones against the sample node
  among them, and the referee with `bun conformance/main.ts`. As for Node, a missing or older Bun fails the check.
- The oldest Bun that is supported is written down in one place, as Node's is.
- A worker built with `bun build --compile` runs a flow to its end, on Linux too, in the E2E suite.
- An ADR amends 0108. The guide, the package's README and `docs/how-to/releasing.md` name Bun.

## Done when

- [ ] The tests and the live tests pass on Bun with none skipped, and still on Node.
- [ ] The referee passes W1 to W12 with the worker on Bun.
- [ ] An E2E test: a compiled Bun worker on Linux runs a flow on the stock server, is killed in the middle, and the run
      ends after its restart.
- [ ] `docs/guide/typescript.md` says which versions of Node and Bun work, and how to run and compile a worker with Bun.
- [ ] The ADR and its row in `docs/adr/README.md`.

## Check

```sh
bash scripts/ci/typescript.sh
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Deno, browsers and CommonJS. Bun's own APIs, such as `bun:sqlite`, in the package: it stays one source for both.
