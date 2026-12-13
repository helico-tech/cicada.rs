# Tasks

Normal lane, **BREAKING** (`AGENTS_VERSION` 5, and `DoorFile`'s fields in `cicada-sandbox`). Version: the unreleased
version `python3 scripts/status.py`'s `release:` line names, or 0.39.0 when nothing is unreleased; open its section in
`CHANGELOG.md` with a summary and the upgrade note. Follow `design.md`; the specs are in `specs/`.

- [ ] 1. **A door without the LLM** (`cicada-sandbox`). Decisions 1 and 6: `DoorFile`'s LLM fields all or none, the
  door without them (404 on the LLM endpoints, no key, a zero usage), the runner's test's doc comment. Verify: the
  door's tests of `specs/sandbox-door`; `cargo test -p cicada-sandbox --all-features`.
- [ ] 2. **The catalog and the check** (`cicada-agents`). Decision 2: the catalog answers its section for a `command`
  spec with a profile; `Checked::llm` keeps and checks it; `egress.harness` gone, `egress.door` new; the rule table's
  rows. Verify: the scenarios of `specs/agent-spec` and "A Claude Code run needs a good LLM".
- [ ] 3. **The run's door** (`cicada-agents`). Decisions 2 and 4: the `DoorRequest` field (absent reads as false), a
  `command` run with a profile gets its door, `door_files` without the LLM part reads no key, `secret` saves the token
  only; its end with `egress`, `llm` and `doorOutputs`. Verify: the scenarios of `specs/agent-run`.
- [ ] 4. **The version.** Decision 5: `AGENTS_VERSION` 5 with its rustdoc; the agent contract snapshots recorded again
  (`CICADA_UPDATE_CONTRACTS=true`). Verify: `cargo test -p cicada-agents --all-features`.
- [ ] 5. **E2E, changelog, handoff and finishing checks.** A `command` run with a profile in `AgentRunDockerTest`
  reaches the egress test's server through the door, and a host outside the profile is refused; the changelog entries
  and the upgrade note; `docs-handoff.md` as the Breakage section says. `cargo fmt --all --check`; `cargo clippy
  --workspace --all-targets -- -D warnings`; `cargo test -p cicada-agents --all-features`; `cargo test -p
  cicada-sandbox --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents -p cicada-sandbox --no-deps`;
  `openspec validate sandbox-door-command --strict`; E2E class `AgentRunDockerTest`. Commit.
