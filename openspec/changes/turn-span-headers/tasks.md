# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md`; the spec is
`specs/turn-observer/spec.md`.

- [x] 1. **The span on `TurnStart`.** `TurnStart::set_span(span: tracing::Span)`, with a doc of decisions 1–3 (one span
  per turn, the last set wins, only the handler runs in it, a panicking observer sets none) and the five-line example
  as a doctest. `Observers::start` keeps the span of the last observer that set one and did not panic, next to the
  headers, and hands it to the executor. Verify: unit tests in `observer.rs` (or `crates/cicada/src/tests`) for the
  last-wins and the panic rules; `cargo test -p cicada --lib observer`.
- [x] 2. **The executor runs the handler in it.** In `runtime/executor.rs`, the handler's future (`(loaded.run)(..)`,
  inside the turn timeout) is instrumented with the turn's span when one is set, and the span is dropped when the
  handler returns or times out; a turn without a span runs exactly as today. Verify: a recorder `Subscriber` written
  in the tests (or `tracing-subscriber` as a dev-dependency of `cicada`) for each scenario of the spec: on a node with
  `TestActors` on virtual time (`#[tokio::test(start_paused = true)]`), and on a worker in
  `crates/cicada/src/tests/runtime/worker_parity.rs`; `cargo test -p cicada`.
- [x] 3. **Changelog and docs handoff.** An Added line under the unreleased heading of `CHANGELOG.md`:
  `TurnStart::set_span`, the handler runs in it on nodes and workers, `tracing::Span` in the public API.
  `docs-handoff.md` carries the text from the design's "Docs this breaks"; nothing blocks. No edit to `README.md`,
  `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace`, `openspec validate turn-span-headers --strict`, commit, then `python3 scripts/gate.py run`.
