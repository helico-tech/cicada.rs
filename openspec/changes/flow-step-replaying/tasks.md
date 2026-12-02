# Tasks

Normal lane. Version: 0.29.4. Follow `design.md`; the spec is `specs/flows/spec.md`. Factory's ask of 2026-12-02.

- [ ] 1. **`Step::replaying`.** The method of decision 1 in `crates/cicada-actors/src/flow.rs`, with the rustdoc of
  decision 4 (a doctest: a line before the first step and one between two steps; the at-least-once and
  no-control-flow rules). Verify: `cargo test -p cicada-actors --lib flow` with a unit test that `replaying()` is true
  after a new step and after a sleep not over as the last entry, in the same execution; `cargo test -p cicada-actors
  --doc`.
- [ ] 2. **Once per point.** The virtual-time test of the design in `crates/cicada-actors/tests/flow.rs` (counts per
  point over a run of several turns, the armed `Continue` delivered now during the sleep, a public `Continue` while
  parked; a step closure that fails once retryably makes the point before it count 2). Verify: `cargo test -p
  cicada-actors --test flow`.
- [ ] 3. **Changelog and handoff.** An Added line under `## 0.29.4 — unreleased` in `CHANGELOG.md` (start the
  section if it is not there; see builder.md, Version); `docs-handoff.md` from the design's "Docs this breaks". No edit
  to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 4. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-actors
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-actors --all-features`; `cargo test -p
  cicada-examples --doc`; `openspec validate flow-step-replaying --strict`; commit.
