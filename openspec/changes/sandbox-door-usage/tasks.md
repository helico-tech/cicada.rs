# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its section;
if 0.37.0 was released before this starts, raise the minor and `AGENTS_VERSION`). Follow `design.md`; the specs are
`specs/agent-spec` and `specs/agent-run`. Builds on `sandbox-door-container` and `sandbox-door-llm` (landed before this
starts): the door's steps, `DoorContainer`, and the E2E's fake `claude` that asks the door.

- [x] 1. **The budget.** Decision 1: `budget` in `HarnessSpec::ClaudeCode`; `LlmBudget.max` (refused below `default`);
  the catalog's `llm.budget` refusals; `ResolvedLlm::new`'s budget argument with the same rule. Verify: "A budget
  within the maximum", "A budget above the maximum", "A budget of 0", "A maximum below the default", 7 places refused,
  a host's budget through `ResolvedLlm::new`.
- [x] 2. **The door's usage read.** Decisions 2 to 4: `DoorContainer` keeps its `/out` in the output store;
  `Setup.usage`; the `doorRead` step after `doorEnd` (at most 1 MiB, store errors retried 3 times, `format` 1, one
  warning when not replaying); `LlmUsage` with `serverToolRequests`, in `RunEnd.llm`. Verify, on virtual time with the
  fake runtime and a `usage.json` in the door's outputs: the end's `llm` matches the file; "No usage file" with a
  missing, bad and other-`format` file; a retried store error; "A run set up before the usage".
- [x] 3. **`budgetExceeded`.** Decision 5: `RunOutcome::BudgetExceeded` replaces `failed` (`programFailed`) and
  `invalidOutput` when the usage says so, keeping every field but `reason`; every other end keeps its own. Verify: "A
  spent budget", "A completed run past its budget", "Another failure past the budget", and `noEnd` and `door`
  unchanged.
- [ ] 4. **E2E.** `AgentRunDockerTest`'s Claude Code run ends with `llm` read through the real output store, its
  `refusals` holding the fake `claude`'s refused path and wrong token. Verify: `CICADA_E2E=1 cargo test -p cicada-e2e
  -- --nocapture` (or the class's filter) on this Mac's Docker.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries and the **Breaking** line for
  `HarnessSpec::ClaudeCode`'s `budget`. The contract snapshots regenerated (`CICADA_UPDATE_CONTRACTS=true`; delete and
  record again an unreleased one the tool refuses). `docs-handoff.md` as the Breakage section says. `cargo fmt --all
  --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `bash
  scripts/ci/feature-builds.sh`; `openspec validate sandbox-door-usage --strict`; the E2E class `AgentRunDockerTest`.
  Commit.
