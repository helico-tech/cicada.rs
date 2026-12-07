---
id: flow-pinned-child.code.1
kind: code
change: flow-pinned-child
round: 1
base: 8c6ae3a00955c249ef2b0bc5c886fc9b67f00e46
head: 4013682832080af6f3a086e135584a8db283ef16
built-by: claude-opus-5-5
requested: 2026-12-07T13:12:44+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-pinned-child.code.1 <file>`.

## Note from the requester

Version: 0.31.0

Builder's report (claude-opus-5-5): all four tasks done. The pin goes in the Outbox; apply passes it to create_raw_with or create_child_raw_with; the journal entry has no pin. Version 0.31.0 set everywhere, docs/openapi.json regenerated, `## 0.31.0 — unreleased` started, docs-handoff.md written.
Checks: fmt pass; clippy workspace and cicada-actors all-features -D warnings clean; cicada-actors all-features 846 passed; cicada-examples --doc 63, --test docs 11; cargo test --workspace with CICADA_PG_URL 4127 passed; openspec validate --strict valid. Not run: gate and E2E.
Beyond the tasks: a doctest on Target::pinned_to; a request_flow test in tests/flow_request.rs. A NUL pin in tests/flow.rs is spelled `<NUL>` in the run's input (an input cannot hold NUL) and turned into the character in the flow.
Docs: handed off (actors guide flow paragraph, two rows of the send-problems table, architecture "Known limitations" line); no blockers.
