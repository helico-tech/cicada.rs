---
id: sandbox-door-container.code.1
kind: code
change: sandbox-door-container
round: 1
base: b584c81972d54654d5c5cf630f2e7639d3a01488
head: 9c1941ac4d92dc4fa8474af6cfade5bd763491e4
built-by: claude-opus-5-5
requested: 2026-12-12T22:39:01+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-container.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head 9c1941ac4d92dc4fa8474af6cfade5bd763491e4 on main b584c819.

Tasks: all 6. 1-4 in commit 0722c687 (new src/door.rs; run.rs, end.rs, llm.rs, secret.rs, container.rs; tests in
tests/run.rs and end.rs); 5 E2E in b4e1ac4e; 6 changelog and handoff in e06ac132 and 9c1941ac.

Checks: fmt; clippy --workspace --all-targets -D warnings and cicada-agents --all-features; cargo test --workspace with
PostgreSQL 5073 passed; cargo test -p cicada-agents --all-features 118; feature-builds.sh; openspec validate --strict;
E2E AgentRunDockerTest on Docker 29: 8 of 8 steps passed (the new step failed twice first on bugs in the test itself:
a sort order and reading the probe's output, both fixed). Not run: the gate.

Departures: a public `DoorRequest` (network, token, ResolvedLlm, time; no separate egress field, the name is in llm),
as a job's request type is public. The door uses the agent's PIDS_LIMIT (512). The run token is two uuid v4s. Step
order: end, doorStop, doorEnd, read, remove, doorRemove. A doorEnd time-out logs one warning only when the step is not
replaying. The run's contract snapshot recorded again (deleted and re-recorded) and a new snapshot
test.agent-run.door.json. e2e/README.md updated (not protected).

Journal of a completed Claude Code run (test the_door_is_stopped_after_the_agent_and_both_are_removed):
["setup","check","secret","door","start","end","doorStop","doorEnd","read","remove","doorRemove"].

Breaking: none in the API. Behaviour: a Claude Code run needs with_secrets on its nodes or ends notStarted (door);
without a hosted runs.door() each such run waits 2 minutes after its agent. Docs: handed off, no blockers.
