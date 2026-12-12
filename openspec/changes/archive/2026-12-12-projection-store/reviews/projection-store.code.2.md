---
id: projection-store.code.2
kind: code
change: projection-store
round: 2
base: 26051ae6bbd3c2152cdb56b0e917dbcaaf4f44ac
head: 966337ffd783e44ff689d8c677f10093a9e58959
built-by: claude-opus-5-5
previous: 68436fa78a07d4dcb8c3fe9d2d6c9b08e51c822f
requested: 2026-12-12T18:46:06+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done projection-store.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Fix round for code review 1 (builder claude-opus-5-5), head 966337ffd783e44ff689d8c677f10093a9e58959, rebased onto main
at 26051ae6 (one CHANGELOG conflict merged under the existing 0.36.3 section).

B1: a source's lock is one of 256 stripe keys (FNV-1a of the address mod 256, odd key space; name keys even).
replace_rows takes name shared then the stripe exclusive; complete_projection name exclusive. A removal takes the
stripes of its actors ascending in one statement (unnest … WITH ORDINALITY … ORDER BY n); the transaction remembers
held stripes. `commit` locks the stripes of every actor it removes (deletes, restarts in place, a stop's tree) before
the first removal. New test a_delete_of_a_tree_of_40000_actors_takes_a_bounded_number_of_locks: failed with 53200 on a
default postgres:17.5-alpine before, passes in ~8 s after; on the compose database (500 connections) it passes either
way. A unit test pins the key values.

Notes: memory.rs doc comments restored; long comments rewrapped; the 16 MiB per actor counts filter fields (unit
test); read_rows split into four statements so the cursor is an index condition under a generic plan (later page
13 ms -> 0.15 ms on 200,000 rows).

Checks: fmt; clippy -p cicada --all-targets --all-features; cargo test -p cicada --all-features with PostgreSQL 2,156
passed; race cases 5x on every store; cargo check -p cicada with each feature alone; docs 11/11; openspec validate.
Not rerun this round: the whole workspace test and --test skill (only cicada and the changelog changed).
