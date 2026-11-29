# Tasks

Fast lane (rustdoc and tests only). Version: the one the change loop gives you (builder.md, Version).

- [x] 1. **Rustdoc.** One sentence on `ReplyRoute::send` (`crates/cicada-actors/src/reply.rs`): a reply to a caller
  that may be gone goes out from a self-message's turn, so only that message fails. Verify: `cargo test -p
  cicada-actors --doc`.
- [x] 2. **Tests.** The three tests of the proposal in `crates/cicada-actors/tests/reply_route.rs`. Verify: `cargo test
  -p cicada-actors --test reply_route`.
- [x] 3. **Handoff.** `docs-handoff.md`: the pattern for the reply sections of `docs/guide/actors.md` and
  `docs/guide/design.md`, with a short example. A CHANGELOG line under the unreleased heading (Changed: docs only).
  Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-actors
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-actors --all-features`; commit.
