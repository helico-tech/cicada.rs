---
id: actor-helpers.code.1
kind: code
change: actor-helpers
round: 1
base: c64da38e90cd6c813129805581b543a881520246
head: bcceb300ec7c066eebd8a493e14fca1fbc2d64fd
built-by: claude-opus-5-5
requested: 2026-12-04T09:38:25+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-helpers.code.1 <file>`.

## Note from the requester

Version: 0.30.1
Builder report (claude-opus-5-5): all 6 tasks done on feat/actor-helpers, head bcceb300.
- Step::address, Cleanup::failure (cleanup gets a copy of the run's failure).
- FlowState::outcome borrows the output, no Clone bound; send_outcome builds its reply from it. A done state with no output (impossible in a checked state) is now a permanent error instead of null.
- FlowRun::initial/start/start_in with the rustdoc the design asks.
- Scheduler::ensure (no retry -> one-attempt policy), DeadLetters::ensure.
- Version 0.30.1 in Cargo.toml, Cargo.lock, both SKILL.md, plugin.json, docs/openapi.json; changelog section.
Checks: fmt; clippy -p cicada-actors -D warnings; cargo test -p cicada-actors --all-features 840 passed; cicada-examples --doc 59, --test docs 11, --test skill 18; cicada-axum --test openapi 14; openspec validate strict.
Departure: task 2's outcome test is in tests/flow_request.rs (it has the reply-receiving actor and child flow).
Not run: PostgreSQL, E2E, whole workspace.
