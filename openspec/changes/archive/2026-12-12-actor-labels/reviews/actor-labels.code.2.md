---
id: actor-labels.code.2
kind: code
change: actor-labels
round: 2
base: 47aac157c0cc17bb98631d9f04cbf7a36632fd1f
head: be04dfe09e5c7a79842c18016075c6fd4ef62c6e
built-by: claude-opus-5-5
previous: 893c4d7a55c67e4f0a76e3baf730985e7144b0ac
requested: 2026-12-12T07:59:21+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-labels.code.2 <file>`.

## Note from the requester

Version: 0.34.0

Round 2 of actor-labels. The builder fixed the blocking finding of actor-labels.code.1 in one commit (head
be04dfe09e5c7a79842c18016075c6fd4ef62c6e): docs-handoff.md sections 6 (upgrading.md: schema version 11) and 7
(operations.md: a line for 0.34.0's schema 11). Only the handoff changed; `cargo test -p cicada-examples --test docs`
11/11. The review's notes went elsewhere: 1, 2 and 4 into actor-label-filter's tasks; 3 and 5 dropped (conformance
and the fixtures cover them).
