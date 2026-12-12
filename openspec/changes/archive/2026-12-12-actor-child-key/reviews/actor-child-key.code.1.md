---
id: actor-child-key.code.1
kind: code
change: actor-child-key
round: 1
base: 24c63202b068b04053798b22aebcc448aecf174d
head: c9cc321ee3dfe75e43bdf0697cc2ed839aa204e0
built-by: claude-opus-5-5
requested: 2026-12-12T08:35:38+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done actor-child-key.code.1 <file>`.

## Note from the requester

Version: 0.34.0

Builder (claude-opus-5-5) report, head c9cc321ee3dfe75e43bdf0697cc2ed839aa204e0 on feat/actor-child-key:

- Tasks 1-4 done. `ActorAddress::child_key` in crates/cicada/src/address/mod.rs with rustdoc and a doctest; no new
  dependency. `fixtures/canonical.json` gains `childKeys` (7 cases: the design's plus a singleton parent), keys
  computed separately in Python and matching; drift detection proven and undone.
- Checks: fmt; clippy workspace and -p cicada --all-features -D warnings; --test fixtures 10; test_package_fixtures 11;
  cicada-examples --doc 81, --test docs 11; cargo test --workspace with PostgreSQL 4481 passed; openspec validate
  strict. No gate, no E2E (none named).
- Departures: none. Docs: handed off, no blockers (core guide Child actors, design guide, http.md fixtures row,
  architecture Ref row).
