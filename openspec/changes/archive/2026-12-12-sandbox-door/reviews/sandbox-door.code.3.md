---
id: sandbox-door.code.3
kind: code
change: sandbox-door
round: 3
base: 1fd77ea9e747780e63446b4353ae7940e34c5956
head: 613856f43dbf1dfd7f76311572fafbe8c878ef7b
built-by: claude-opus-5-5
previous: dcaa4c2b1b4647e49a9aa6a130a801c90db2bca6
requested: 2026-12-12T20:09:48+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door.code.3 <file>`.

## Note from the requester

Version: 0.36.3

Round 3 (builder claude-opus-5-5), head 613856f43dbf1dfd7f76311572fafbe8c878ef7b on main 1fd77ea9. Round 2 passed; this
round is the rebase after a CHANGELOG conflict (projection-api landed), with round 2's notes. No code changed since
round 2.

Rebase: CHANGELOG.md conflicted in 09d7cc73: projection-api's four Added entries, then the door's, under the one 0.36.3
section; the summary keeps the bold projections warning and ends with a sentence on `cicada-sandbox door`.

Round 2 notes (613856f4): design.md decision 3 says the door sets content-type application/json itself (and the
no-proxy rule); the door's CHANGELOG entry rewrapped at 120, naming the 403 for a missing or different
anthropic-version and the log line's escaped, cut model; docs-handoff.md Status lists the checks by round and commit.

Checks on the new head: fmt; clippy -p cicada-sandbox --all-targets --all-features; cargo test -p cicada-sandbox
--all-features 146 (33 door); cicada-examples --test docs 11; openspec validate --strict.
