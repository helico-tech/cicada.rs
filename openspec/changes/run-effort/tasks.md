# Tasks

Normal lane, **BREAKING** (design, Breakage). Version: the unreleased version `python3 scripts/status.py`'s `release:`
line names (0.39.0, opened by `sandbox-door-command`); add to its section and its upgrade note. Follow `design.md`;
the specs are in `specs/`.

- [x] 1. **The replay.** Decision 2: replay both recordings' request bodies through the door with the new rule, from a
  scratch test that is not committed, never copying a raw record into the repository. Any refusal: stop and report.
  Verify: the count of bodies and of refusals by key.
- [x] 2. **The door's rule** (`cicada-sandbox`). Decision 2 for the top-level `output_config`. Verify: the door's tests
  of `specs/sandbox-door`; `cargo test -p cicada-sandbox --all-features`.
- [x] 3. **The runner's effort** (`cicada-sandbox`). Decision 1: the run file's `Effort`, `ClaudeCode::effort` and
  `--effort`. Verify: the scenarios of `specs/sandbox-runner`.
- [ ] 4. **The spec's effort** (`cicada-agents`). Decisions 1 and 3: `HarnessSpec::ClaudeCode`'s `effort`, mapped into
  the run file; the snapshots put back and recorded again. Verify: the scenarios of `specs/agent-spec`; `cargo test -p
  cicada-agents --all-features`.
- [ ] 5. **Changelog, handoff and finishing checks.** Entries under the version's section and its upgrade note (the
  three breaks); `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets -- -D warnings`; `cargo test -p cicada-agents --all-features`; `cargo test -p cicada-sandbox
  --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents -p cicada-sandbox --no-deps`; `openspec
  validate run-effort --strict`. Commit.
