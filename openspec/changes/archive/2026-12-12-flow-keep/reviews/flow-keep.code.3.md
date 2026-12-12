---
id: flow-keep.code.3
kind: code
change: flow-keep
round: 3
base: 57a91c398714e509aea0eb1478c26df524e1d472
head: 21b5a6eebd0fe36055448ec016edfdbc37ff7c7b
built-by: claude-opus-5-5
previous: 750b7da35363a9ab32018d7944f0e9bc0f42db0e
requested: 2026-12-12T10:18:08+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-keep.code.3 <file>`.

## Note from the requester

Version: 0.35.0

Round 3, allowed by the owner (F1: yes, 2026-12-12) after round 2 still blocked. Text only, no code. Builder
(claude-opus-5-5), head 21b5a6eebd0fe36055448ec016edfdbc37ff7c7b on feat/flow-keep, rebased on main 57a91c39 without
conflicts.

Please check only: (1) round 2's blocking finding: no place in CHANGELOG.md or the handoff says to delete every run
that ended before 0.35 without skipping runs whose saved reply route belongs to a flow (`reply.run` set); (2) the
handoff's section 1 lists start_in apart and states sends after a removal correctly, and its new section 4 names the
edit to docs/guide/actors.md near line 1302. ADR 0101's sentence "Runs that ended before get no removal; a host
deletes them." is the loop's to fix at landing (with the status Accepted).

Checks on the new head: fmt; cicada-examples --test docs 11 passed.
