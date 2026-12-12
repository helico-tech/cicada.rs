# Tasks

Normal lane. Version: 0.36.0 (open on main as `## 0.36.0 — unreleased`; add to it). Follow `design.md`; the spec is
`specs/agent-run`. Tests run on virtual time with `TestActors` and `FakeRuntime`.

- [x] 1. **The container job.** Decisions 1, 2 and 4: the dependencies (`cicada-sandbox` with `default-features =
  false`), the exemption in `scripts/ci/dependency-trees.sh`, `Runs`, `AGENTS_VERSION`, `AgentRuns`, and
  `AgentContainer` with its spec, inputs, outputs and `MAX_TURN`. Verify: "The container's spec", and a bind mount
  whose source is not absolute ends `notStarted`.
- [x] 2. **`RunEnd` and how a run ended.** Decisions 5 and 6, as a pure function of the container's end and the files
  read, with the closed `reason`. Verify: "A result the agent changed", "Ends of the container", "No end file", "An end
  file the agent wrote", as unit tests of the function.
- [x] 3. **The run's main path.** Decision 3 without pools: `setup`, `check`, `start`, `end`, `read`, `remove`, the
  answer. Verify: "A completed command run", "A refused spec", "No answer from the policy or the store", "A reused run
  key", "No end in time".
- [x] 4. **Pools and cancel.** Decisions 3 and 7. Verify: "A placed run", "A refused pool", "Pools added while a run
  waits", "A cancelled run", "A cancel whose container never ends".
- [ ] 5. **Contract, changelog, handoff and finishing checks** (ADR 0083: no gate). A test `Runs` type's contract
  snapshots in `crates/cicada-agents/tests/contracts` (both types); an `Added` entry in 0.36.0; `docs-handoff.md` as
  the design's Breakage says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test -p cicada-agents --all-features`; `cargo test -p cicada-examples --test docs` and `--test skill`;
  `bash scripts/ci/dependency-trees.sh`; `cargo deny check advisories`; `openspec validate agent-run --strict`.
  Commit.
