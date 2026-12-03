---
id: serve-requires-auth.code.1
kind: code
change: serve-requires-auth
round: 1
base: 56600922976d056fc21d3a9e4da94b3a51590ab3
head: e3f9b6264eabb8ab403125cfa5e5f42f0c300d4a
built-by: claude-opus-5-5
requested: 2026-12-03T09:52:45+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done serve-requires-auth.code.1 <file>`.

## Note from the requester

Version: 0.30.0 (BREAKING)

Builder report (claude-opus-5-5): tasks 1-5 done, with the change loop's decisions on design review 2 folded in
(commit 78c6dea3: design Review section, spec deltas, tasks, proposal Crates now cicada-app, cicada-sample-service,
cicada-e2e, cicada-axum, cicada-client; ADR 0090). OpenSpec refuses renamed scenarios under MODIFIED, so two
requirements with false titles are REMOVED and re-ADDED under new names; the tokens-file rule is its own requirement;
MODIFIED blocks for the operator-flag requirement, the host's view of serve, the unknown/short-token scenarios; a
sample-execution delta. cicada-axum BEARER text, docs/openapi.json, cicada-client rustdoc and evals.json updated.
Checks: fmt ok; clippy -D warnings clean on the five crates and the workspace; cicada-app --all-features with
PostgreSQL 253 passed; cicada-sample-service 45; cicada-axum 199; cicada-client 90; cicada-examples --doc 59,
--test docs 11, --test skill 18; full E2E 77 passed; openspec validate --strict ok. Not run: cargo test --workspace.
Departures: the E2E compose file defaults CICADA_NO_AUTH to true (a stack with API_TOKEN needs CICADA_NO_AUTH=false);
SingleNode::with_file in e2e/src/docker.rs has no caller any more, left in place.
Docs: handed off, no blockers (README quick start, app guide, operations, HTTP guide, architecture, upgrade guide,
e2e/README.md, SKILL.md bullet).
