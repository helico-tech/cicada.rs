# Tasks

Fast lane. Version: the unreleased one `python3 scripts/status.py` names (0.33.1 if 0.33.0 is out). Follow
`proposal.md`.

- [ ] 1. **`get_actor`'s rustdoc.** In `crates/cicada/src/runtime/system.rs`, make the rustdoc of
  `ActorSystem::get_actor` say what the returned `ActorSnapshot` holds, the time of the last turn included, or link to
  `ActorSnapshot` for its fields; keep the route `GET /actors/{type}/{key}` and say that an absent instance is `None`.
  Check the rustdoc of `ActorSnapshot` (`crates/cicada/src/runtime/results.rs`) against its fields while there, and
  fix it only if it misses one. Verify: `cargo doc -p cicada --no-deps` with no warnings.
- [ ] 2. **Two uneven breaks.** Rewrap the rustdoc of `Cleanup::give_back` in
  `crates/cicada-actors/src/flow/pools.rs` (the paragraph "It pairs only with …") and the doc comment of `Oversee` in
  `crates/cicada-actors/tests/flow_request.rs` at 120 columns, with the same words. Verify: `cargo fmt --all --check`;
  no line over 120 columns in either file.
- [ ] 3. **Changelog and handoff.** A Changed line (rustdoc only) under the unreleased version in `CHANGELOG.md` (see
  builder.md, Version); `docs-handoff.md` saying no user prose changes. Verify: `cargo test -p cicada-examples --test
  docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada -p cicada-actors
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features --doc`; `cargo test -p
  cicada-actors --test flow_request`; `openspec validate rustdoc-touchups --strict`; commit.
