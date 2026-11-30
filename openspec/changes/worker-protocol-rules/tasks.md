# Tasks

Normal lane. Version: 0.29.1, set as builder.md (Version) says. Follow `design.md` and ADR 0089 (stays Proposed); the
spec is `specs/conformance-fixtures/spec.md`.

- [x] 1. **The fixture.** `fixtures/worker.json`, format 1: `about`; `rules` W1–W12 with id, title and source ADRs, as
  ADR 0089 names them; `app` with the contract text of `conformance.probe` (decision 3), its hash, one sentence per
  message and the start-up steps (decision 4). Compute the hash with the Rust implementation once and write it in;
  no update switch. Verify: `python3 -c 'import json; json.load(open("fixtures/worker.json"))'`.
- [x] 2. **Its test.** In `crates/cicada/tests/fixtures.rs` (decisions 1 and 5): format, rule ids `W1`..`W12` in order
  and each named as `**W<n> ` in `docs/adr/0089-rules-for-a-worker-over-http.md`, the contract's hash and validity as a
  type, the message names against `app.messages`. Verify: `cargo test -p cicada --test fixtures`.
- [x] 3. **Packaging and the release driver** (decision 6): `worker.json` in `FIXTURES` of
  `scripts/package-fixtures.py`, in `archives()` of `scripts/gate.py`, and in the fixture set of
  `scripts/test_gate_release.py`; `scripts/test_package_fixtures.py` checks five members and refuses a missing
  `worker.json`. Verify: `python3 -m unittest discover -s scripts -p 'test_*.py'`.
- [x] 4. **Changelog and handoff.** An Added line under `## 0.29.1 — unreleased`; `docs-handoff.md` from the design's
  Docs section. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada --all-targets
  --all-features -- -D warnings`; `cargo test -p cicada --all-features`; the script tests;
  `openspec validate worker-protocol-rules --strict`; commit.
