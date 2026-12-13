# Tasks

Normal lane, **BREAKING** through the contract snapshot (design, decision 2). Version: the unreleased version
`python3 scripts/status.py`'s `release:` line names (0.38.0 with `run-record-not-started`); add to its section. Follow
`design.md`; the spec is `specs/agent-run`.

- [x] 1. **`doorOutputs` in the end.** Decisions 1 and 3: the field, its rustdoc (a run without an end, the race), set
  from the saved `setup` on every end after the `door` request. Verify: the five scenario tests; the contract snapshot
  recorded again (`CICADA_UPDATE_CONTRACTS=true`); `cargo test -p cicada-agents --all-features`.
- [ ] 2. **The E2E reads the named key.** `AgentRunDockerTest` reads the door's `usage.json` from the end's
  `doorOutputs`. Verify: `CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture`.
- [ ] 3. **Changelog, handoff and finishing checks.** An entry under the version's section (BREAKING only through the
  snapshot, under its `AGENTS_VERSION` raise); `docs-handoff.md` as the Breakage section says. `cargo fmt --all
  --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p cicada-agents --all-features`;
  `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`; `openspec validate door-outputs-end --strict`;
  E2E class `AgentRunDockerTest`. Commit.
