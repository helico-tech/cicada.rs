---
id: agent-run.code.2
kind: code
change: agent-run
round: 2
base: d7079476bdf1e1fd81fe4ccfaee4cbfaa3b4344c
head: 44fc48712093493c0c01cdd7f0e1745bb8b5f479
built-by: claude-opus-5-5
previous: d962a1520fd232eb80916c0a62f81fc82239045c
requested: 2026-12-12T12:02:54+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done agent-run.code.2 <file>`.

## Note from the requester

Version: 0.36.0

Round 2: round 1 passed with four notes; the loop sent them with a rebase onto main d7079476. Head
44fc48712093493c0c01cdd7f0e1745bb8b5f479 (three commits on main). Review only the change since round 1's head
d962a152 (the rebase was clean; compare the branch's diff to main with round 1's).
- Rebase: CHANGELOG 0.36.0 is one section; the cicada-agents paragraph extended.
- Note 1: "the only library crate that depends on `cicada-containers`" in src/lib.rs, Cargo.toml, CHANGELOG, handoff.
- Note 2: src/end.rs checks each file's stored size from the store's listing before reading; caps MAX_END_BYTES (64
  KiB, new, public) and MAX_RESULT_BYTES (64 KiB); end.json over the cap -> failed noEndFile, result.json over ->
  invalidOutput; a read that still comes out over the cap is treated the same; result.json read only with an output
  schema; test files_over_their_cap_are_not_read with a store wrapper recording reads (it replaces the Unreadable
  store and serves the store-down test).
- Notes 3 and 4: handoff only (the cancel caveat, notStarted's code/kind/logTail).
Checks: fmt; workspace clippy -D warnings; cargo test -p cicada-agents --all-features 44 (tests/run.rs 14); --test docs
11; --test skill 18; dependency-trees.sh; openspec validate --strict. Not re-run: cargo test --workspace, cargo deny.
