---
id: transcript-failed-detail.code.1
kind: code
change: transcript-failed-detail
round: 1
base: 5757e24dc04dad91b9b09ec2571b87d494401be1
head: 7b64143f7159fb499577a47f199d9e04219dccae
built-by: claude-opus-5-5
requested: 2026-12-13T04:36:33+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done transcript-failed-detail.code.1 <file>`.

## Note from the requester

Version: 0.37.1.

Built by a Claude builder on main 9651cb9a; the change loop rebased it cleanly onto main 5757e24d (only
`openspec/changes/` moved), its own diff unchanged.

Builder's report, in short:
- Task 1: `route.rs`'s `failed` sends one fixed message per `TranscriptError` kind, each ending `; see the node's
  log`; before it, the route logs the error with `runs = R::TYPE` and `run = %address`, `warn` for an unavailable
  actors' store, `error` otherwise; the rustdoc of `transcript_router` lists the messages and says they may change;
  the two route tests in `crates/cicada-agents/tests/transcript.rs` check the exact text, the store's marker absent,
  and the log line (level, type, address, error text).
- Task 2: one `Fixed` entry under 0.37.1; the section summary left alone (another change adds to 0.37.1); handoff.
- Checks: fmt; clippy -p cicada-agents all targets all features -D warnings; cargo test -p cicada-agents
  --all-features 231 passed; rustdoc -D warnings; openspec validate --strict. Not run: gate, E2E, PostgreSQL.
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.
