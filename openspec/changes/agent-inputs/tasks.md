# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section; if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md` and ADR
0104; the specs are `specs/agent-spec`, `specs/agent-run` and `specs/container-actor`.

- [x] 1. **The reference and the cap.** Decisions 1 and 4: `StoredInput`, `RunSpec::stored_inputs` and its own check;
  `Limits::input_bytes` in the catalog and `PartialLimits`, `limits.input`. Verify: "A stored input that names an
  input twice" and each other refusal of decision 1; "Over the author's maximum"; 0 refusing any stored input.
- [ ] 2. **The copy.** Decision 5: `Inputs::stored` and `StoredCopy` in `cicada-containers`, read before create, mode
  0o644. Verify: "A stored file is gone", "A stored file of another size", "No store", a retried store error backing
  off.
- [ ] 3. **The record and the check.** Decisions 2 and 3: `/cicada/run.json` with `format` 1 in the `check` step, the
  check's steps in order, the copies saved with the check's outcome, `outputsUnavailable`. Verify: "Not an agent
  run's outputs", "A record it cannot read", "A file that is not there", "Too large", "The store cannot answer", a
  running run replaying unchanged.
- [ ] 4. **The marks and Docker.** Decision 3, step 5, and decision 6's E2E. Verify: "The producer's marks", "Marks
  along a chain", "No way out passes along"; "One run feeds the next" in `AgentRunDockerTest` with
  `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture` (or the class's filter) on this Mac's Docker.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries; the contract snapshots recorded again
  (`CICADA_UPDATE_CONTRACTS=true`; delete and record again an unreleased one the tool refuses). `docs-handoff.md` as
  the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo test --workspace`; `bash scripts/ci/feature-builds.sh`; `openspec validate agent-inputs --strict`; the E2E
  class `AgentRunDockerTest`. Commit.
