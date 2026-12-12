---
id: agent-image.code.1
kind: code
change: agent-image
round: 1
base: ffe78187d34531e039b6ab641db5ee37563a7de0
head: 92468d25af33a55d7e6eb8e6e1e381d6f1901595
built-by: claude-opus-5-5
requested: 2026-12-12T12:15:51+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-image.code.1 <file>`.

## Note from the requester

Version: 0.36.0

Builder: claude-opus-5-5. Head 92468d25af33a55d7e6eb8e6e1e381d6f1901595 on feat/agent-image.
Report:
- Task 1: images/agent/Dockerfile with sandbox (FROM scratch), command and claude-code; header with the build from a
  tag and a user's own image; root .dockerignore comment names both builds.
- Task 2: e2e/tests/suite/agent_run_docker.rs, the twelfth class; docker::build_agent_images and AGENT_IMAGES built
  right after the sample image; hooks and teardown remove by name=^cicada-rs-e2e-agent-.
- Task 3: CHANGELOG summary and Added entry under 0.36.0; docs-handoff.md.
Checks: each target built here (arm64, OrbStack), sandbox image 3.7 MB; cicada-sandbox --version 0.36.0 in command and
claude-code, claude --version 2.1.346; the E2E class passed 4/4 in 50.8 s, no cicada-rs-e2e-agent- container left;
fmt; clippy workspace -D warnings and -p cicada-e2e --all-features; cargo test -p cicada-e2e (no CICADA_E2E) 1; --test
docs 11; --test skill 18; openspec validate --strict. Not run: full E2E, cargo test --workspace (the batch gate).
Departures: no cicada-agents code changed (the proposal's Crates names it for ordering); e2e gains cicada-agents,
cicada's sqlite feature and tempfile. Extra: the Claude Code step reads the run's transcript from the output store and
checks it shows "2.1.346 (Claude Code)". The e2e/README.md paragraph is in the handoff, as the design asks.
Breaking: none. Docs: handed off, no blockers.
