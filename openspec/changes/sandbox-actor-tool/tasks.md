# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section). Follow `design.md`; the spec is `specs/agent-run`. Builds on `sandbox-app-tools` (`ToolProvider`,
`tools_router`) and `sandbox-app-tools-run` (the E2E host's app route), landed before this.

- [x] 1. **The inbox and its contract.** Decisions 2 and 5: `ToolReply`, `ToolInbox` (`cicada.tool-inbox`) with its
  family, first reply kept, `expire` stopping it; `docs/reference/contracts/cicada.tool-inbox.json` with its drift
  test. Verify: a second reply and a late one ignored, `expire` stopping the inbox, the contract matching.
- [x] 2. **The provider and the wait.** Decisions 1, 3 and 4: `ActorTools`, `.tool` and its errors, the create, the
  delayed `expire`, the send, the reads every 200 ms, the errors and their logs. Verify: "A reply", "An error reply",
  "No reply", "A late reply", "A reply after the expiry", "An inbox without its expiry", a closure's `ToolError`, a
  failing target send without the store's text, the refused limits and names; on virtual time with `TestActors`.
- [x] 3. **Docker.** The E2E host's provider as an `ActorTools` with `echo` answered by a test actor and `lookup`'s
  error reply. Verify: `CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture` (or the class's filter) on this Mac's
  Docker, `sandbox-app-tools-run`'s step unchanged.
- [x] 4. **Changelog, handoff and finishing checks.** `Added` entries; `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`;
  `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`; `bash scripts/ci/feature-builds.sh`;
  `openspec validate sandbox-actor-tool --strict`; the E2E class `AgentRunDockerTest`. Commit.
