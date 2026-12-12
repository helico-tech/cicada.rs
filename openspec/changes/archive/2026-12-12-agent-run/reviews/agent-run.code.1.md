---
id: agent-run.code.1
kind: code
change: agent-run
round: 1
base: 6bda7077d5ddd54c318f93ba2f12710063517b87
head: d962a1520fd232eb80916c0a62f81fc82239045c
built-by: claude-opus-5-5
requested: 2026-12-12T11:54:37+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-run.code.1 <file>`.

## Note from the requester

Version: 0.36.0

Builder: claude-opus-5-5. Head d962a1520fd232eb80916c0a62f81fc82239045c on feat/agent-run, two commits on main 6bda7077
(main has since landed sandbox-mcp and more openspec commits; CHANGELOG 0.36.0 merges at landing).

Report:
- Task 1: the container job; cicada-sandbox with default-features = false; the exemption in dependency-trees.sh; one
  rustdoc line in cicada-containers/src/lib.rs saying cicada-agents depends on it.
- Tasks 2-4: RunEnd and the end mapping, the main path, pools and cancel.
- Task 5: contract snapshots test.agent-run.json and test.agent-container.json in crates/cicada-agents/tests/contracts;
  changelog; handoff.
Checks: fmt; workspace clippy -D warnings; crate clippy all features; cargo test -p cicada-agents --all-features 43
(tests/run.rs 13: one per scenario plus the contract test); cargo test --workspace 4667 passed (no PostgreSQL); --test
docs 11; --test skill 18; dependency-trees.sh; cargo deny check advisories; openspec validate --strict. Not run: E2E.
Readings of the design (the loop accepts both):
- A store error answers `failed` (`outputs`) only for a container that exited normally; one that ended failed,
  timedOut or stopped keeps that outcome, without the usage fields.
- The endMismatch check runs before the runner's `stopped` is trusted.
Names chosen: with_permits, with_placement(pool, needs), ContainerRequest, END_ROOM, PIDS_LIMIT, CONTAINER_MAX_TURN.
The container sets no command or entrypoint: the image owns them. The spec and policy types derive JsonSchema, as they
are part of the two contracts.
Breaking: none. Docs: handed off, no blockers.
