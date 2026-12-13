# Tasks

Normal lane, not breaking. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (0.40.0);
add to its section. Follow `design.md`; the specs are in `specs/`.

- [x] 1. **The drop** (`cicada-agents`). Decisions 1 and 2 in `Checked::tools`, the marks kept. Verify: the scenarios
  of `specs/agent-run`; the two tests' `command` case as the design's Tests say; `cargo test -p cicada-agents
  --all-features`.
- [x] 2. **The help, the rustdoc and `/ready`** (`cicada-sandbox`, `cicada-agents`). Decisions 3 and 4. Verify: the
  scenario of `specs/sandbox-door`; `cargo test -p cicada-sandbox --all-features`.
- [ ] 3. **Changelog, handoff and finishing checks.** The two CHANGELOG lines and `docs-handoff.md` as the Breakage
  section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test -p
  cicada-agents --all-features`; `cargo test -p cicada-sandbox --all-features`; `RUSTDOCFLAGS="-D warnings" cargo doc
  -p cicada-agents -p cicada-sandbox --no-deps`; `openspec validate door-without-llm-tools --strict`. Commit.
