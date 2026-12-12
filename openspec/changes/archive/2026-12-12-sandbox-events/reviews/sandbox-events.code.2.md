---
id: sandbox-events.code.2
kind: code
change: sandbox-events
round: 2
base: e049e42ec3748e77508cb4e75e92469be8e93b56
head: b61fa8b1831ba94e22fc293a740ad3d1aa383b02
built-by: claude-opus-5-5
previous: 54c6b58d0d25e9cbb5630a8975e06c9afb9f6856
requested: 2026-12-12T10:21:58+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-events.code.2 <file>`.

## Note from the requester

Version: 0.35.0

Round 2 after a rebase conflict at landing (round 1 passed). Builder (claude-opus-5-5), head
b61fa8b1831ba94e22fc293a740ad3d1aa383b02 on feat/sandbox-events, rebased on main e049e42e (container-follow and
flow-keep landed and opened 0.35.0).

Please check only the resolution: CHANGELOG.md keeps one `0.35.0 — unreleased` section; a sandbox-events paragraph in
its summary after the others ("It breaks nothing."); the two cicada-sandbox entries under Added after the others; no
other change against round 1's head 54c6b58d beyond the rebase. Cargo.toml, skills, plugin file and openapi already
read 0.35.0 on main.

Checks on the new head: fmt; cargo test -p cicada-sandbox 23 unit, 6 integration, 6 doc; cicada-examples --test docs
11. Not rerun: the full workspace.
