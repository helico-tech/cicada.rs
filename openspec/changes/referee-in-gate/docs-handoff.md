# Docs handoff for referee-in-gate

Version: 0.29.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada-conformance` has a second binary, `cicada-conformance-app`: the reference worker. It is an `App` that hosts
  `conformance.probe` as `fixtures/worker.json` describes it and runs the fixture's start-up steps (`app.start`: create
  `conformance.probe/a` with `{"pings":0}`, then send it a `Ping`) from `App::on_start`. It has every command of an
  `App` binary; the one that matters is `worker --server`. `cargo install --git https://github.com/helico-tech/cicada.rs
  --tag v0.29.1 cicada-conformance` installs both binaries.
- A run of the reference worker passes every rule, W12 included:
  `cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'`. The test
  `crates/cicada-conformance/tests/app_worker.rs` runs exactly this (in a cleared environment, see below) in
  `cargo test`, about 11 s; it replaces the in-process self-test of `conformance-referee` (`tests/self_test.rs` is
  gone). A change that makes `worker --server` of an `App` break a rule, for example by following redirects, fails
  `cargo test` and so the gate.
- `fixtures/worker.json`: `app.contract` and `app.hash` are now the contract the Rust actor derives, with `$schema`,
  `title` and `format` keywords and without `additionalProperties`; the hash is
  `sha256:f16a1e78412dc5bb2801ba8252e2bee9fcde56a94768c03154cb1c65b028c4b8`. A port copies the contract text from the
  fixture and registers it as it is. A test in `cicada-conformance` (`app::tests`) compares the derived contract with
  the fixture's, text and hash.
- The spec of the referee now names the exit statuses 130 and 143 for SIGINT and SIGTERM; the code had them already.

## 1. The reference run in the worker author's how-to

**Where.** The how-to for worker authors that introduces `cicada-conformance` (asked for by the `conformance-referee`
handoff; not written yet), a section such as `Try a passing worker first`.
**Text.** Before porting, run the referee against the reference worker to see what a passing report looks like:

```sh
cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'
```

Every rule passes, W12 included. Then replace the command with the one that starts your worker.
**Caveats.** The referee sets only `CICADA_SERVER`, `CICADA_TOKEN` and `CICADA_NODE_ID`; the worker inherits the rest of
the environment. The worker under test should read no other settings from it, or the run depends on the shell it
starts in. An `App` worker reads `CICADA_STORE` (which wins over the server), `CICADA_CONTEXT`, the user's config file,
`CICADA_TYPES` and the tuning variables; the workspace test therefore clears the environment:
`exec env -i CICADA_SERVER="$CICADA_SERVER" CICADA_TOKEN="$CICADA_TOKEN" CICADA_NODE_ID="$CICADA_NODE_ID"
CICADA_CONFIG=<a path that does not exist> RUST_LOG=warn cicada-conformance-app worker --server "$CICADA_SERVER"`. A
missing config file reads as empty.

## 2. The fixture's contract text

**Where.** The same how-to, where it tells a port to implement the conformance app of `fixtures/worker.json`.
**Text.** Register the contract text of `app.contract` as it is: it is the contract the Rust actor derives, keywords
such as `$schema`, `title` and `format` included, and its hash is `app.hash`. A contract written by hand from the
message descriptions has another hash, and the referee refuses it as a contract conflict.

## 3. The map row of `AGENTS.md`

**Where.** `AGENTS.md`, `Map`, the row of `crates/cicada-conformance` (added by the `conformance-referee` handoff, if
not yet there).
**Text.** Name both binaries: `cicada-conformance`, the referee, and `cicada-conformance-app`, the reference worker
(the conformance app in the library's hidden module `app`), with `tests/app_worker.rs` running the second through the
first.

## Blocking

None.

## Status

Proposed text only; no protected file was edited. Checks: `cargo test -p cicada-conformance` (39 passed),
`cargo test -p cicada --test fixtures` (9 passed), `cargo test -p cicada-examples --test docs` (11 passed); the
workspace checks are in the build report.
