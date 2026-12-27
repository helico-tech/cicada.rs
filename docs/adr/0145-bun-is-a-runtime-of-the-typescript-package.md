# 0145. Bun is a runtime of the TypeScript package

Date: 2026-12-27

## Status

Accepted (2026-12-27, task T13; the owner asked for it on 2026-12-26). Amends
[ADR 0108](0108-a-typescript-package-in-this-repository.md): its decision 4 names Node alone, and its list of what is
not in the first version names Bun. No guarantee and no wire format changes.

## Context

The package ran on Bun already, by report: the quickstart, a worker killed in the middle of a flow, `sendAndWait`, the
change streams, a turn longer than its lease, a graceful stop and `bun build --compile`. Nothing in the gate ran it
there, so a change could break Bun and nobody would see it. A team that wants one binary without a Node installation
asked for Bun as the runtime of a worker.

The tests on Bun failed eight times. Four of the failures were not the package's:

- `bun test` runs every file in one process, and `node --test` one process for each file. A test that mocked
  `performance.now` twice and did not restore it left the mock to the next file, where the waits of the client never
  ended. The same four waits ended against a real server.
- `bun test` stops a test after 5 seconds, `node --test` never. The packed project and the live tests take longer.
- The text of a refusal, the name of the runtime and the hook that points the package's name to its sources are the
  runtime's: V8 says "circular structure", JavaScriptCore "cyclic structures"; Node has `registerHooks`, Bun
  `Bun.plugin`.

One failure was the package's: `startDevNode` called `unref` on the pipes of the node it starts, and Bun's pipes have
none.

## Decision

1. **Node 26 or later and Bun 1.5.0 or later are supported.** Both are written in `engines` of
   `typescript/package.json`, the one place of the oldest version of each. The package stays one source, ESM only,
   without a dependency. It uses no API of Bun: `bun:sqlite` and the like stay out, and so does Deno.
2. **The gate runs the package on both.** `scripts/ci/typescript.sh` runs the tests on a `serve` node and the live tests
   on a `dev` node once with Node and once with Bun, and the referee with `exec bun conformance/main.ts`, which must
   judge W1 to W12 and pass them. A test that skips on Bun fails the check, as on Node. A missing `bun`, or one older
   than `engines.bun`, fails it; it never skips.
3. **A test asks for what both runtimes do.** It does not ask for the text of V8. A method that a test mocks once is
   restored at the end of the test. One that it mocks twice is not, on either runtime, and as Bun runs all files in one
   process the mock reaches the next file: such a test restores it itself. A test that starts a program starts it with
   the runtime that runs the test.
4. **A compiled worker is supported.** `bun build --compile --target bun-linux-x64 worker.ts` makes a binary for Linux,
   with the sources of the package in it. The E2E class `TypeScriptFlowDockerTest` compiles one for the architecture of
   the Docker machine, runs it in a container on the network of the stock server, kills it while a flow sleeps and
   starts it again: the run ends in the new process.
5. **What differs is in `Worker`, `HttpTurnSource` and `startDevNode`, nowhere else.** `about.runtime` says `bun 1.5.0`
   or `node 26.15.1` (ADR 0139). The package needs from its runtime `AsyncLocalStorage` and `setImmediate`,
   `JSON.rawJSON` and the `source` of a reviver, and `crypto.subtle` with `Uint8Array.toHex`; both have them.
6. **On Bun a worker's own calls go through `node:http`.** Bun runs at most 256 requests of `fetch` at once in a
   process. Slow calls of the handlers would hold up `/leases/renew` and `/leases/complete`, and leases would be lost:
   12 runs of `step.all` over 30 calls of 45 seconds, on a worker with 16 turns at once, made 360 calls and lost no
   lease on Node. On Bun with `fetch` they made 420 calls and lost 12 leases, so work was done again; over `node:http`
   they made 360 calls and lost none.
   `HttpTurnSource` therefore sends over `node:http`, on Bun only, unless the program set its own `fetch`: with the
   option, or in place of the global one, before the package loads or after. Bun gives no way to ask whether a function
   is its own `fetch`, so the text, the name and the lack of a `prototype` decide, which tells a wrapper, a bound
   function, a `Proxy` and a mock of `bun:test` from it. What does not look like Bun's own counts as the program's.
   The calls have connections of their own, so `http.globalAgent` holds none up. `node:http` reads `HTTP_PROXY`,
   `HTTPS_PROXY` and `NO_PROXY` for them, and not all that Bun's `fetch` does: it ignores `ALL_PROXY` and a proxy without
   `http://`, and in `NO_PROXY` a CIDR range and the subdomains of a plain domain. The exact host, `.example.com` and
   `*.example.com` work. The package matches no hosts itself: the guide names the forms, and the option `fetch`, which
   gives Bun's rules back, under the limit. Every end of a call settles it, its time limit and the stop of the worker
   among them. The limit stays for the calls of the handlers and for streams; the guide names it and
   `BUN_CONFIG_MAX_HTTP_REQUESTS`.
7. **`startDevNode` leaves its node in a test file that imports `bun:test`,** as Bun fires no exit event there. The
   guide says so: `await using` or `stop()` in `afterEach` removes the node. The package uses no `bun:test`.

## Consequences

- The gate runs the TypeScript tests twice and the referee twice, and needs Bun on the machine of the gate.
- A change to the package that only one runtime runs fails the check, where before it passed.
- The two counts of tests differ: Node's reporter counts the 42 subtests and the 6 files of helpers (743), Bun's runner
  counts neither (695). Every test runs on both.
- Deno, browsers and CommonJS stay out of scope.
