---
id: permits-reply-route.code.2
kind: code
change: permits-reply-route
round: 2
base: 8e87102eda9ef373c7a90062e5925f63b3d80b39
head: bb324873184ceea771d0c5dd95e69c1db0bf5047
built-by: claude-opus-5-5
previous: 25a0814e07342631e46ead1dba8ed6fa53cdb44f
requested: 2026-12-07T13:56:07+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done permits-reply-route.code.2 <file>`.

## Note from the requester

Version: 0.31.0

Round 2: round 1 passed with four notes; the builder fixed them in text only (rustdoc, docs-handoff.md, CHANGELOG.md), no code: (1) the hash claim dropped (hashes strip descriptions); (2) the rollback reason corrected; (3) examples use `.map_err(HandlerError::permanent)?`; (4) one sentence on the late `Stopped` race in the rustdoc of acquire_with, ask_with and the permits actor, and in the handoff. Checks: fmt clean; cicada-actors --doc passed; cicada-examples --test docs 11 passed. The proposal and design keep the plain `?` as the agreed record. Check the diff from the previous head only; a short report is enough.
