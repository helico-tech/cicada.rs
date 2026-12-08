---
id: pool-ensure.code.1
kind: code
change: pool-ensure
round: 1
base: 563d59984f8a4a2d3a7280c4a479f874ce2fe777
head: 96883fa63ff46d7154229a2f8dca483cfad4a6fe
built-by: claude-opus-5-5
requested: 2026-12-08T10:57:38+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done pool-ensure.code.1 <file>`.

## Note from the requester

Version: 0.32.0

Builder report (claude-opus-5-5), grouped pool-ensure + scheduler-slot + member-probe-timeout on feat/pool-ensure:
all 6 tasks. Checks: fmt; clippy workspace -D warnings and cicada-actors all features; cargo test -p cicada-actors
--all-features 961 passed; cicada-examples --doc 67, --test docs 11, --test skill 18; cargo test --workspace with
PostgreSQL 4289 passed; openspec validate --strict all three; docs/reference/contracts unchanged. No E2E (none uses
these calls), no gate.
Departure from task 4: the log test
probe_timeouts_are_logged_once_when_they_start_and_once_when_the_probe_answers_again is in
crates/cicada-actors/tests/placement_duplicate.rs, not placement_member.rs: in placement_member.rs it failed 3 of 6
runs (other tests there hit the same log lines without a capture installed, and the capture missed lines);
placement_duplicate.rs already reads what the member logs, and it passed 8 runs in a row there. Said in the commit,
changelog and handoff.
