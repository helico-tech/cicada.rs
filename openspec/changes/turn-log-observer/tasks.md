# Tasks

Normal lane. Version: 0.30.1. Follow `design.md`; the specs are `specs/turn-observer` and `specs/test-support`.
From the Factory investigation of 2026-12-04 (owner: H3, H4). Factory's `crates/factory/src/turns.rs` is the model
for `TurnLog`; it is not in this repository, so `design.md` decisions 1 to 4 are the full description.

- [x] 1. **`TurnLog`.** Decisions 1 to 3 in `crates/cicada/src/observer.rs`: the observer, its lines, levels, fields
  and span, `tokio::time::Instant` for `took`, with rustdoc listing the lines and the target. Verify: `cargo test -p
  cicada --lib observer` with tests on a captured subscriber (`tracing::subscriber::with_default`, no global state)
  for the turn-observer spec's scenarios: done with one send, failed, retried, cancelled, dropped without a commit, a
  handler line inside the span, no payload in any line, `took` on virtual time.
- [x] 2. **`TestActorsBuilder::register`.** Decision 5 in `crates/cicada/src/testing/harness.rs`, registered in the
  hosted types' step, every failure a `StartError` naming the type. Verify: `cargo test -p cicada --features testing`
  with tests that a registered, unhosted type can be created and runs no turn, and that a conflicting contract of the
  same name fails `build` with a `StartError` naming the type.
- [x] 3. **Changelog and handoff.** Added lines under `## 0.30.1 — unreleased` in `CHANGELOG.md` (start the section if
  it is not there; see builder.md, Version); `docs-handoff.md` from the design's "Docs this breaks", including the span
  order with a host's own span observer. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada --all-targets
  --all-features -- -D warnings`; `cargo test -p cicada --all-features`; `cargo check -p cicada` with each feature
  alone (`sqlite`, `postgres`, `testing`); `cargo test -p cicada-examples --doc`; `openspec validate turn-log-observer
  --strict`; commit.
