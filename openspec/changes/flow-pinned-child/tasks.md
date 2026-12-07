# Tasks

Normal lane. Version: 0.31.0. Follow `design.md`; the spec is `specs/flow-sends`. From Factory's agent-run ask of
2026-12-07 (owner: F1).

- [x] 1. **`Target::pinned_to`.** Decisions 1 and 2 in `crates/cicada-actors/src/flow.rs`: the method on every
  `Target`, with rustdoc (chain it after `create` or `child`; a pin is fixed at the create; replay does not check it),
  and the misuse refusal in `prepare` for a pin without a create. Verify: `cargo test -p cicada-actors --lib flow` and
  a test in `tests/flow.rs` that `Target::existing(&a).pinned_to(node)` fails the turn permanently with the misuse
  message, without new actor effects or progress, and the run stays in its phase.
- [x] 2. **The pinned create.** Decisions 3 and 4: the pin in the `Outbox`, and `apply` creating with
  `create_raw_with` or `create_child_raw_with` and `CreateOptions::new().pinned_to(node)`. The journal entry stays as it
  is. Verify: `cargo test -p cicada-actors --test flow` with virtual-time tests that a pinned child, a pinned
  independent actor and a pinned child run of `request_flow` have `pinned_to == Some(node)` in their snapshots; that a
  replay creates nothing again and the entry holds no pin; that a pinned create of an existing unpinned actor keeps it
  unpinned; that a pin of 201 characters fails the turn permanently, also when the target exists; and that an unpinned
  create is unchanged.
- [x] 3. **Changelog and handoff.** Lines under the `0.31.0` section of `CHANGELOG.md` (see builder.md, Version);
  `docs-handoff.md` from the design's Docs section, including the "Known limitations" line of `docs/architecture.md`.
  No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [x] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `openspec validate flow-pinned-child --strict`; commit.
