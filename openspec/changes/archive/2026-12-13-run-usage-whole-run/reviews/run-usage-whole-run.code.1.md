---
id: run-usage-whole-run.code.1
kind: code
change: run-usage-whole-run
round: 1
base: 578529f6f0844ecb976e2bfaba8c1b3b0c5c2347
head: 1e7db4fde51c58b84b15ddd537d0533be22f2b6b
built-by: claude-opus-5-5
requested: 2026-12-13T10:17:02+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done run-usage-whole-run.code.1 <file>`.

## Note from the requester

Version: 0.40.0 (unreleased; this change is not breaking).

The builder's report (claude-opus-5-5): tasks 1 and 2 done, no departures. `ClaudeCodeParser::result` sums each kind
over `modelUsage` when it is an object with at least one model (a missing field 0), else `usage`; cost stays
`total_cost_usd`. Tests: one model (443 -> 796), two models, absent/null/{}; each asserts the event and
`parser.end(..).usage`; the recorded streams unchanged. Also took door-price-tiers' review note: a door test that the
mid-answer budget check charges the step price (`an_answer_under_way_past_the_step_counts_its_input_at_the_step_for_
the_budget`; fails with the step turned off). CHANGELOG: a summary paragraph and a `Changed` entry under 0.40.0.
Checks: fmt; clippy workspace and cicada-sandbox with all features; cicada-sandbox 264 passed; cargo doc -D warnings;
openspec --strict. Not run: E2E, workspace tests. Docs: handed off, no blockers.
