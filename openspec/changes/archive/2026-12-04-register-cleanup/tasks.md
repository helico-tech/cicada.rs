# Tasks

Fast lane. Version: the unreleased one `python3 scripts/status.py` names (0.30.2 if 0.30.1 is out). Follow
`proposal.md`.

- [x] 1. **One registration helper.** A private helper in `crates/cicada` that registers a contract and turns the
  result into an `Option<StartProblem>`; the node's start-up (`crates/cicada/src/runtime/system.rs`) and
  `TestActorsBuilder::register` (`crates/cicada/src/testing/harness.rs`) use it, with the same errors and texts. Only
  `TestActorsBuilder::register` runs the contract check of `register_contract` first, as before; start-up does not
  (no behaviour change). Verify: `cargo test -p cicada --all-features` (the conflict tests of start-up and
  `crates/cicada/tests/registration.rs` stay green unchanged).
- [x] 2. **The long comment.** Wrap line 2 of `crates/cicada-actors/tests/dead_letters.rs` at 120 columns. Verify:
  `cargo fmt --all --check`.
- [x] 3. **Changelog and handoff.** A Changed line (internal) under the unreleased version in `CHANGELOG.md` (see
  builder.md, Version); `docs-handoff.md` saying no user prose changes. Verify: `cargo test -p cicada-examples --test
  docs`.
- [x] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-actors
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features`; `cargo test -p cicada-actors
  --test dead_letters`; `cargo check -p cicada` with each feature alone; `openspec validate register-cleanup
  --strict`; commit.
