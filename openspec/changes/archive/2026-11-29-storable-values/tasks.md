# Tasks

Normal lane. Version: the one the change loop gives you (builder.md, Version). Follow `design.md`; the spec is
`specs/value-depth/spec.md`.

- [x] 1. **The helpers.** `storable_text` and `storable_value(&Value, max_depth)` with `NotStorable` (`TooDeep`,
  `KeyClash`) in `cicada::runtime::limits`, with rustdoc and a doctest. Verify: unit tests for each scenario of the spec
  (the deep value on a 256 KiB thread, leaked by the test); `cargo test -p cicada --lib`.
- [x] 2. **The users.** `crates/cicada-containers/src/actor/text.rs` and the core's `completion::sanitize` use the
  helper, with the same output as before. Verify: their existing tests unchanged and passing; `cargo test -p cicada
  -p cicada-containers --all-features`.
- [x] 3. **A handler stores untrusted JSON.** The runtime test of the design on virtual time with `TestActors`.
  Verify: `cargo test -p cicada`.
- [x] 4. **Changelog and handoff.** An Added line under the unreleased heading; `docs-handoff.md` from the design. No
  edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [x] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada
  -p cicada-containers --all-targets --all-features -- -D warnings`; `cargo test -p cicada --all-features`;
  `cargo test -p cicada-containers --all-features`; `openspec validate storable-values --strict`; commit.
