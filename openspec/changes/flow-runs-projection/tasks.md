# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section). Follow `design.md`; the spec is `specs/` of this change. Builds on `flow-ended-at` (`FlowState::ended_at`)
and `app-projections` (the projection API), landed before this.

- [x] 1. **`FlowRuns` and its row.** Decisions 1 to 4: `FlowRuns` with `.flow::<F>()`, `NAME` `cicada.flow-runs`,
  `VERSION` 1, the refusals (none named, declared twice), a flow named twice counted once; `FlowRunRow` and
  `FlowRunStatus`, the filters `type` and `status`; the row's schema pinned in
  `crates/cicada-actors/tests/contracts/cicada.flow-runs.json` with its check; the rustdoc on a new type filling in and
  on dropping a type. Verify, with `TestActors` on virtual time: every scenario of the spec, the `type` filter, a type
  that is not named, the schema snapshot.
- [x] 2. **The worked example.** `examples/src/flow_runs.rs`: hosts a flow, fails a run and reads it from the
  projection, run as a test of `cicada-examples`. Verify: `cargo test -p cicada-examples`; if the skill test needs a
  route for the new example, report `Docs: blocked` with the route in the handoff.
- [ ] 3. **Changelog, handoff and finishing checks.** `Added` entries; `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p cicada-actors`;
  `cargo test -p cicada-examples`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-actors --no-deps`; `bash
  scripts/ci/feature-builds.sh`; `openspec validate flow-runs-projection --strict`. Commit.
