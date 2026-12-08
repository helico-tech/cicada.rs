# Tasks

Normal lane. Version: 0.32.0. Follow `design.md`; the spec is `specs/management-api`. From Factory's ask of
2026-12-08 (owner: J6).

- [ ] 1. **One "unavailable" rule.** Decision 3: one crate-private helper that says whether a client error or status
  is worth asking again (a transport error that is not a request-building error; `408`, `429`, `502`, `503`, `504`),
  used by `turns.rs`, `actor_api.rs` and the new call, without changing what those two classify. Verify:
  `cargo test -p cicada-client --lib` (the existing `[408, 429, 502, 503, 504]` assertions still pass).
- [ ] 2. **`ActorClient::wait_state`.** Decisions 1, 2 and 4 to 7 in `crates/cicada-client/src/lib.rs`, with rustdoc
  (what is asked again, `None` for a missing actor, no deadline: wrap it in `tokio::time::timeout`, skipped errors are
  dropped), and the doc comment of `ClientError::Invalid`. Verify: the tests of the design's Tests section in
  `crates/cicada-client/tests/client.rs`, in real time with an `every` of a few milliseconds:
  `cargo test -p cicada-client --test client`.
- [ ] 3. **Changelog and handoff.** A line under the `0.32.0` section of `CHANGELOG.md` (see builder.md, Version);
  `docs-handoff.md` from the design's Docs section. No edit to `README.md`, `AGENTS.md` or the handwritten docs.
  Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-client`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `openspec validate client-wait-state --strict`; commit. No E2E class uses the new call; the batch gate runs the
  suite.
