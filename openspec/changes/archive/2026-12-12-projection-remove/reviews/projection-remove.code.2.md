---
id: projection-remove.code.2
kind: code
change: projection-remove
round: 2
base: a4367ed371906b3293350ac2a335afd56f9b1a7d
head: 6ce386e5a181d5541e33a15898b74043d3d995bb
built-by: claude-opus-5-5
previous: 167ed1f5b8b7d7365817e627000c0b8dfff5629f
requested: 2026-12-12T20:30:06+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-remove.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Round 2 (builder claude-opus-5-5), head 6ce386e5a181d5541e33a15898b74043d3d995bb. Round 1 passed; this round is the
rebase after a CHANGELOG.md conflict (sandbox-door landed), with round 1's three text notes.

Rebase: the conflict came up on the changelog commit (now 1ab02c6c): the summary has both the sentence on `cicada
delete projection` and main's on `cicada-sandbox door`; Added keeps the corrected `get rows` wording (JSON escapes,
\u007f) and the four projection-removal entries, then main's door entry. No other file conflicted.

Notes (6ce386e5): json_cell's rustdoc rewritten; the stray blank line under Changed removed; docs-handoff.md section 3
says `-o json` prints {"name", "versions"} while other delete commands ignore -o.

Checks on the rebased head: fmt; clippy -p cicada-app --all-targets; cargo test -p cicada-app; cicada-examples --test
docs 11. Not re-run: the workspace and PostgreSQL (passed before the rebase).
