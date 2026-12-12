---
id: sandbox-changes.code.1
kind: code
change: sandbox-changes
round: 1
base: 291135f776fbd82ad57e0c33f60fb78730693a4f
head: 82b2365e03f1f22e02382809565b4c66f0a534f6
built-by: claude-opus-5-5
requested: 2026-12-12T19:08:29+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-changes.code.1 <file>`.

## Note from the requester

Version: 0.36.3

Builder claude-opus-5-5, head 82b2365e03f1f22e02382809565b4c66f0a534f6, five commits on main 291135f7.

Tasks: 1 spec and run file; 2 checkout without the image's git config and 3 the step (one commit: the shared git
helper in crates/cicada-sandbox/src/changes.rs has no warning-free state between them; one runner test per
scenario); 4 the node; 5 the MCP notes; 6 E2E, changelog, handoff. All done.

Checks: cargo fmt --all --check clean; cargo clippy --workspace --all-targets -D warnings clean, per-crate
--all-features clean for cicada-sandbox and cicada-agents; cargo test --workspace with PostgreSQL 4769 passed (doctests
91, docs 11, skill 18); cicada-sandbox runner tests 41 (one waits out the 60 s); CICADA_E2E=1
CICADA_E2E_ONLY=AgentRunDockerTest 6 passed with a_run_gives_back_its_changes_as_a_patch; docker build --target sandbox
OK; openspec validate --strict. Not run: the full E2E suite.

Departures: AGENTS_VERSION 1 -> 2 (agent-inputs not built; it must not raise it again in this batch); contract
snapshots regenerated from main's version; ADR 0105 stays Proposed.

Patch states: written, none, tooLarge (over a quarter of outputBytes), lost. Every checkout now ignores the image's git
config (system LFS, core.autocrlf no longer apply); images before 0.36.3 refuse runs that ask for changes. Both agent
type versions rise by one (rolling upgrade).

Docs: handed off, no blockers (docs-handoff.md items 1-7, with the $id caveat of submit_schema).
