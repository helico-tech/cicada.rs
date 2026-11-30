# Tasks

Normal lane. Version: 0.29.1, set as builder.md (Version) says. Follow `design.md`; the spec is
`specs/worker-conformance/spec.md`. Built on `conformance-referee` (with `referee-fault-scenarios`), landed before.

- [x] 1. **The app in the library and its contract in the fixture.** Move the Rust conformance actor of
  `tests/self_test.rs` into the `pub` `#[doc(hidden)]` module `app` of `cicada-conformance` (decision 3). Replace
  `app.contract` and `app.hash` of `fixtures/worker.json` with the contract the actor derives, and add the test that
  they are equal (decision 4); drop the `FixtureHash` wrapper. Verify: `cargo test -p cicada-conformance --lib`;
  `cargo test -p cicada --test fixtures`.
- [x] 2. **The reference binary.** `cicada-conformance-app`, a second `[[bin]]`: an `App` hosting the actor, with
  `app.start` in `App::on_start` (decision 1); `cicada-app` as a dependency without store features. Verify:
  `cargo run -p cicada-conformance --bin cicada-conformance-app -- --help`.
- [x] 3. **The test.** `tests/app_worker.rs` runs every scenario at once through the binary in a clean environment
  (decision 2); every rule passes, W12 included. Remove `tests/self_test.rs`. Verify:
  `cargo test -p cicada-conformance --test app_worker`. A scenario the App worker fails is reported, not loosened.
- [x] 4. **Two findings of the referee's review.** The tests that check a worker's process group is gone after the
  kill (the launcher test and `tests/interrupt.rs`) retry the check for up to a second, as a killed child can linger
  as a zombie for a moment. The spec's exit statuses now include 130 and 143 (this change's spec delta); the code
  already has them. Verify: `cargo test -p cicada-conformance`.
- [x] 5. **Changelog and handoff.** An Added line under `## 0.29.1 — unreleased`; `docs-handoff.md` from the design's
  Docs section. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [x] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
  -- -D warnings`; `cargo test --workspace`; `openspec validate referee-in-gate --strict`; commit.
