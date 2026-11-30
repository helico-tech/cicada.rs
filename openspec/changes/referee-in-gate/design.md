# Design

## Context

`conformance-referee` judges W1–W12 from outside and runs the Rust `Worker` in-process through every scenario in
`cargo test` (its self-test). That self-test builds its own HTTP client and conformance app; it does not run the real
`cicada worker --server` path of an `App`: reading `CICADA_SERVER`, `CICADA_TOKEN` and `CICADA_NODE_ID`, its client
without redirects and with a time limit per call (`crates/cicada-app/src/config.rs`), its start-up hooks over HTTP
(ADR 0088) and its shutdown.

## Decisions

1. **A reference worker binary.** `cicada-conformance-app`, a second `[[bin]]` of `cicada-conformance`: an `App` that
   hosts `conformance.probe` as `fixtures/worker.json` describes it and runs `app.start` from `App::on_start`. Cargo
   gives a package's binaries one dependency list, so the whole crate, and `cargo install` of the referee, now depends
   on `cicada-app`, without store features. `cargo install` installs this binary too, so a worker author can see a
   passing run before porting. Not taken: a binary in `sample-service/` or `examples/` (a test there cannot
   find another package's binary through `CARGO_BIN_EXE_*`), an example target (no binary path for tests).
2. **A test, not a gate policy entry, in a clean environment.** `tests/app_worker.rs` runs the referee's library with
   the command launcher on `exec env -i CICADA_SERVER="$CICADA_SERVER" CICADA_TOKEN="$CICADA_TOKEN"
   CICADA_NODE_ID="$CICADA_NODE_ID" CICADA_CONFIG=<a path that does not exist> <bin> worker --server
   "$CICADA_SERVER"`, through every scenario at once: every rule passes, W12 included (the app has start-up code).
   Reason: `worker` also reads `CICADA_STORE` (which wins over the server), `CICADA_CONTEXT` and the user's config
   file, `CICADA_TYPES` and the tuning variables; a developer's environment must not change the run. If a config path
   that does not exist is refused, the builder uses an empty file in a temporary folder instead. The default shutdown
   grace is kept: the turn of `stop-during-sleep` ends about 1 s after the stop. `cargo test --workspace` is part of
   the full gate already. Not taken: a check in `scripts/gate-policy.json` (a second way to run the same test, and a
   change to the gate's scripts for nothing).
3. **The app in the library, the self-test replaced.** The Rust conformance actor moves into a `pub` `#[doc(hidden)]`
   module `app` of the library, which the binary wraps in an `App`. This test replaces the in-process self-test of
   `conformance-referee` (`tests/self_test.rs` goes): it covers the same scenarios through the real worker command,
   and two runs would add about 60 s of real time to `cargo test`. Not taken: a shared file through `#[path]` (two
   copies compiled), keeping both tests (time for no extra coverage).

4. **The fixture takes the contract Rust derives.** A Rust actor's contract comes from its types, and its message
   schemas always carry `$schema` and `title`, so the hash of a Rust conformance app never equals the hand-written
   contract of `fixtures/worker.json` (found while building `conformance-referee`, whose self-test works around it
   with a `FixtureHash` wrapper). `app.contract` and `app.hash` become the contract the Rust actor derives, keywords
   included; ports copy the contract text from the fixture, so it costs them nothing. A test in `cicada-conformance`
   compares the actor's derived contract with the fixture's, text and hash, so they cannot drift; the fixtures test
   of `cicada` keeps checking the hash of the text. The wrapper goes with the self-test. Not taken: an actor type with
   a hand-written contract (a new API in `cicada` for a test tool), keeping the wrapper (then no real worker passes).

5. **Two findings of the referee's code review** go here, as this change works in the same crate: the process-group
   checks of two tests retry for up to a second (a killed child can linger as a zombie), and the spec lists the exit
   statuses 130 and 143 that the referee already has.

## Tests

- `crates/cicada-conformance/tests/app_worker.rs` as above; about 30 s of real time. The judges' unit tests stay.
- The derived contract of the Rust conformance actor equals `app.contract` and `app.hash` of `fixtures/worker.json`.

## Docs

Handoff only: the how-to for worker authors names `cicada-conformance-app` as the reference run
(`cicada-conformance --command 'cicada-conformance-app worker --server "$CICADA_SERVER"'`) and warns that the worker
under test should not read other settings from the environment; the `AGENTS.md` map row names both binaries.
