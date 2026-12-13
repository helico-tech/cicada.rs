---
id: sandbox-actor-tool.code.1
kind: code
change: sandbox-actor-tool
round: 1
base: bbf66653e28b0e145cab310a093f1f9a2b65f94f
head: 479b8ad0c294c0b7638b0218afb0e5eb03b821ea
built-by: claude-opus-5-5
requested: 2026-12-13T03:32:57+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-actor-tool.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude builder on main a83dbfea; the change loop rebased it cleanly onto main bbf66653 (only
`openspec/changes/` moved), head 479b8ad0, its own diff unchanged.

Builder's report, in short:
- Tasks 1-4 done: `ToolReply`, the inbox `cicada.tool-inbox` with its contract `docs/reference/contracts/cicada.tool-inbox.json`
  and a drift test in `crates/cicada-agents/tests/actor_tools.rs`; `ActorTools` in `crates/cicada-agents/src/actor_tools.rs`
  with 11 tests on virtual time; the E2E host's provider is an `ActorTools` with a desk actor (`echo`, and `lookup`'s
  error reply reaching the agent as a tool error); `e2e` drops `async-trait`, adds `schemars`; changelog and handoff.
- Checks: fmt, clippy -D warnings, cargo doc -D warnings, feature-builds.sh, openspec validate --strict pass;
  `cargo test --workspace` 5255 passed, 0 failed (PostgreSQL skipped). E2E `AgentRunDockerTest`: run 1 had 2 failures,
  one the known door-start hang (fixed by the separate change `docker-secret-files-start`), one the builder's own wrong
  expectation that the door counts `lookup`'s error reply as an error (the door counts only its own failures), fixed in
  the test; run 2: 12 passed, 0 failed.
- Departures: `ToolInboxActor`, `ToolInboxMsg` and `ToolInboxState` are public too (the drift test needs
  `contract_of::<ToolInboxActor>()`, as in `cicada-actors`); `.tool` returns `Result<Self, String>` like `ToolDef::new`;
  a failed read of the inbox is logged once per call and the wait goes on to the limit (the design leaves it open); a
  reply after the limit is kept if first, but nothing reads it.
- Docs: handed off, not blocked (agents guide section, lists of ready-made types, AGENTS.md map row).

Do not run Docker or the E2E suite: Docker may be in use by another builder.
