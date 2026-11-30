# Tasks

Normal lane. Version: 0.29.1, set as builder.md (Version) says. Grouped siblings (ADR 0083): this change and
`referee-fault-scenarios`, one design (`design.md`), one build. Follow the design, ADR 0089 and the conformance app of
`fixtures/worker.json` (from `worker-protocol-rules`, landed before this build); the spec is
`specs/worker-conformance/spec.md`.

- [x] 1. **The crate and the server.** `crates/cicada-conformance` in the workspace (decision 1), the per-scenario
  server of decision 4 with its record, and the `Launcher` trait with the command launcher (decision 2: process group,
  the three variables, `SIGTERM` then `SIGKILL`). Verify: `cargo test -p cicada-conformance` (server answers and
  record, a launcher test with a small shell command).
- [x] 2. **Normal scenarios and their judges** (the design's normal list; decisions 3, 5 and 6). Verify: judge unit
  tests, a passing and a failing record per rule they cover.
- [x] 3. **Report and command line** (decision 7): the format-1 JSON, the stderr summary, the exit statuses, `--report`
  and `--only`. Verify: unit tests of the report and the exit status; `cargo run -p cicada-conformance -- --help`.
- [x] 4. **Fault scenarios and their judges** (`referee-fault-scenarios`, the design's fault list). Verify: judge unit
  tests, a passing and a failing record per rule they cover.
- [x] 5. **Self-test.** The conformance app in Rust in `crates/cicada-conformance/tests/`, the Rust `Worker` over
  `ActorClient` with a client like `cicada worker`'s, through every scenario at once; every rule passes or is not
  applicable. Verify: `cargo test -p cicada-conformance --test self_test`. A scenario the Rust worker fails is
  reported, not loosened.
- [ ] 6. **Changelog and handoff.** An Added line under `## 0.29.1 — unreleased`; `docs-handoff.md` from the design's
  Docs section, naming both changes. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 7. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets
  -- -D warnings`; `cargo test --workspace`; `cargo deny check advisories` if a dependency was added;
  `openspec validate conformance-referee --strict`; commit.
