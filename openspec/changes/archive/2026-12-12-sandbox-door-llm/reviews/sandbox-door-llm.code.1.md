---
id: sandbox-door-llm.code.1
kind: code
change: sandbox-door-llm
round: 1
base: 712f20e556ab6c8b04226469366919783fbfb130
head: 5d5976e54016a36264ad846d8ec1147838ada4e5
built-by: claude-opus-5-5
requested: 2026-12-12T23:06:35+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-llm.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head 5d5976e54016a36264ad846d8ec1147838ada4e5, four commits on main 712f20e5 (main has
since moved only in openspec/changes/: sandbox-door-usage and sandbox-door-egress described and ready).

Tasks: all 5. 1 the run file's door and the wait: new private module crates/cicada-sandbox/src/ready.rs. 2 Claude
Code's environment: RunContext::env_remove. 3 the agent's request: doorToken; the unreleased snapshot
test.agent-container.json deleted and recorded again at version 4. 4 E2E: fake claude and its Dockerfile, plus
e2e/README.md. 5 changelog (the summary's two "does not use the door yet" lines rewritten, the image rebuild in the
upgrade notes) and the handoff.

Checks: fmt; clippy --workspace --all-targets -D warnings; cargo test --workspace with PostgreSQL 5086 passed;
cicada-sandbox and cicada-agents with --all-features clippy and tests; feature-builds.sh; openspec validate --strict;
E2E AgentRunDockerTest on Docker 29.4: 8 passed. No gate.

Departures: the proposal's Decided section says ANTHROPIC_AUTH_TOKEN while design decision 4 says ANTHROPIC_API_KEY;
the builder followed the design (the proposal line is stale). The door URL check is strict: exactly
http://<host>:<port>; a trailing /, a missing port or an upper-case host is badInput.

Breaking: none in the API; agent images built before 0.37.0 must be rebuilt (their runner does not know door and ends
every Claude Code run with one badInput). Docs: handed off, no blockers (agents guide, operations, upgrade guide, two
architecture rows).
