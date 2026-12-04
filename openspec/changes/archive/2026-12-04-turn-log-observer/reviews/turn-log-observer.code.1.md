---
id: turn-log-observer.code.1
kind: code
change: turn-log-observer
round: 1
base: 44ab76cbaa5801e39ee7e4c194281d97ab0974f4
head: dfc935d535592f8eb380760de02a88f8c7f07af5
built-by: claude-opus-5-5
requested: 2026-12-04T09:43:51+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done turn-log-observer.code.1 <file>`.

## Note from the requester

Version: 0.30.1
Builder report (claude-opus-5-5): all 4 tasks done on feat/turn-log-observer, rebased on main 44ab76cb (actor-helpers landed), head dfc935d5.
- TurnLog in crates/cicada/src/observer.rs; register in crates/cicada/src/testing/harness.rs, tests in crates/cicada/tests/registration.rs.
- Changelog: added to the existing 0.30.1 section; version places come from main, the branch changes none.
Departures: tests capture with set_default (thread-local guard, async tests), the span unit test with with_default; retry logged as the Delivery (e.g. `in PT5S` or an instant), since the runtime reschedules with Delivery::After; register registers right after initialize registers the hosted types, in call order (confirmed by the loop as the design's intent); failures: StartError ContractConflict with actor = Rust type name, or Other for a definition fault / invalid contract.
Checks on dfc935d5: fmt; clippy -p cicada all-features -D warnings; cargo check -p cicada with no features, sqlite, postgres, testing; cargo test -p cicada --all-features 1945 passed; cicada-examples --doc 59, docs 11, skill 18; openspec validate strict.
Not run: other crates, E2E.
