---
id: serve-survives-closed-stdout.code.2
kind: code
change: serve-survives-closed-stdout
round: 2
base: 60a505ef2aaeb344e8a9a56b3fdfee0aaef8dbf6
head: 08a6f1f938ecc568a8cd5437a96b13de4f8df648
built-by: claude-opus-5-5
previous: 93b77d78c6f260f00716461d00a3c2b23f7a5a9b
requested: 2026-12-02T17:53:24+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done serve-survives-closed-stdout.code.2 <file>`.

## Note from the requester

Version: 0.29.3

Fix round 1 (claude-opus-5-5): the blocking finding of code review 1 (scenario "The server fails after the tasks
started" without a test) is fixed by the change loop's pick (a1): the spec delta REMOVES "An early end of a task stops
the node" (Reason: the scenario is unreachable, axum 0.8's graceful serve never errors; Migration: none) and ADDS
"A task that ends early stops the node" with the same text and the two tested scenarios. OpenSpec refuses a MODIFIED
block that drops a scenario. design.md Review section updated. Only spec and design text changed, no code.
Checks: openspec validate --strict ok; cicada-examples --test docs 11 passed.
