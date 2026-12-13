---
id: sandbox-app-tools-run.code.1
kind: code
change: sandbox-app-tools-run
round: 1
base: 7400175135e0473b822495e12a2dc42265bcc34a
head: 720ab81cc5668906f8d73c2e0340ffbfff06ca68
built-by: claude-opus-5-5
requested: 2026-12-13T03:05:30+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-app-tools-run.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Built by a Claude subagent (opus) from `tasks.md`; head ae4738d3, rebased cleanly by the change loop onto main
74001751 (only `openspec/changes/` moved; the branch's own diff is unchanged), now 720ab81c.

Builder's report, in short:
- Tasks 1-4 done; task 5 done except a fully green `AgentRunDockerTest`, left unticked. The new step
  `the_apps_tools_go_through_its_doors_mcp` passed both E2E runs on OrbStack; each run failed one other step with a
  door's end that did not come within 2 minutes (`usage.json` missing): first the egress step, then
  `a_runs_tools_go_through_its_doors_mcp`. The same class on main 74001751 failed the same way in
  `a_runs_egress_passes_a_listed_host_only`. The change loop treats it as a flake already on main, diagnosed and fixed
  in a change of its own before the batch gate; not this change's to fix.
- Checks passed: fmt; clippy workspace -D warnings and agents/sandbox/e2e --all-features; `cargo test --workspace`
  with PostgreSQL 5243 passed; feature-builds (17 builds); openspec validate. The three unreleased contract snapshots
  were refused at the same version, deleted and recorded again.
- Departures: the app's URL rule is written in `cicada-agents` (`check_app`), not taken from a public sandbox function;
  the run's key is percent-encoded by a small encoder of its own; `e2e/Cargo.toml` gains `axum` and `async-trait`; the
  builder switched its worktree to main and back for the baseline run, leaving nothing changed.
- Breaking: `Resolved.app` and `CatalogConfig.app`; an older door image refuses `app` over HTTP (run fails `door`); the
  door and the route answer an `MCP-Protocol-Version` they do not speak by its method instead of 400; the door's inputs
  count in 4 KiB pages against the 1 MiB bound. Docs: handed off, no blockers.
