# Tasks

Normal lane. Version: 0.34.0 (the batch `actor-labels` opened; this adds under Added). Follow `design.md`; the specs
are `specs/actor-addressing` and `specs/conformance-fixtures`; ADR 0099 is written.

- [x] 1. **`ActorAddress::child_key`.** Decisions 1–3: `pub fn child_key(&self, name: &str) -> String` in
  `crates/cicada/src/address/mod.rs`, with rustdoc that states the rule, that it never changes, the collision bound and
  the cases of decision 2, and a doctest. The base32 is a few lines of code; no new dependency (`sha2` is there).
  Verify: unit tests in the address module (12 characters of `[a-z2-7]`, the same input the same key, another name or
  address another key, an empty name, a name with `0x00`, a key that a typed ref with one string field takes as its
  key and gives back unchanged in its address). Run `cargo test -p cicada --lib address`.
- [x] 2. **Fixtures.** Decision 4: a list `childKeys` in `fixtures/canonical.json` (cases `name`, `address`, `child`,
  `key`; the cases the decision names; canonical addresses only; `about` extended) and a check in
  `crates/cicada/tests/fixtures.rs` that each case's key equals `child_key` and its `name` is unique. Prove drift
  detection once by changing one expected key locally and seeing the test fail, then undo it. Verify:
  `cargo test -p cicada --test fixtures` and `python3 -m unittest discover -s scripts -p 'test_package_fixtures.py'`.
- [x] 3. **Changelog and handoff.** In the `0.34.0` section of `CHANGELOG.md`, `ActorAddress::child_key` under Added
  (naming the tests and ADR 0099). `docs-handoff.md` (template in `.claude/skills/change-loop/builder.md`) from the
  design's Breakage section and decision 5. No edit to `README.md`, `AGENTS.md` or the guides. Verify:
  `cargo test -p cicada-examples --test docs`.
- [x] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-examples --doc`; `cargo test --workspace`; `openspec validate actor-child-key --strict`;
  commit.
