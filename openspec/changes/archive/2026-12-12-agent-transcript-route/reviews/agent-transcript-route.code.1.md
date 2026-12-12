---
id: agent-transcript-route.code.1
kind: code
change: agent-transcript-route
round: 1
base: 527bc98829f8bfbc66b6e548b7f13208719ee097
head: fd4dee15eb7f0f8a1346c9f0108498af49190edd
built-by: claude-opus-5-5
requested: 2026-12-12T18:42:03+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-transcript-route.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder's report (claude-opus-5-5), head fd4dee15eb7f0f8a1346c9f0108498af49190edd, two commits on main:

Tasks: 1 the router `AgentRuns::transcript_router(&self, system)` in `crates/cicada-agents/src/route.rs`; 2 the
answers before the stream; 3 changelog entry under 0.36.3, docs-handoff.md, finishing checks.

Checks: fmt; clippy -D warnings (workspace, and cicada-agents all features); cargo test -p cicada-agents
--all-features 69 tests and 6 doctests, 10 new (one per route scenario) in tests/transcript.rs; cargo test
--workspace 4747 passed; cicada-examples --test docs 11, --test skill 18; cargo deny check advisories ok; openspec
validate --strict. Not run: PostgreSQL tests (no store change), E2E (no task asks), gate.

Departures: the key comes from a named path parameter `{key}` so a host can nest the router under a path with its own
parameters; axum's path rejection maps to 404. An empty `Last-Event-ID` or `from` answers 400.

Breaking: none; one function, `axum` a dependency of cicada-agents. Docs: handed off, no blockers.
