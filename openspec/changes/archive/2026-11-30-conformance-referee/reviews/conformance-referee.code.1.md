---
id: conformance-referee.code.1
kind: code
change: conformance-referee
round: 1
base: b777b814af17b5041c2fb3d55f1603d35e7052be
head: 0c6cbabad64a5cfeda44a1ed304cb22ad47d8d37
built-by: claude-opus-5-5
requested: 2026-11-30T15:44:45+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done conformance-referee.code.1 <file>`.

## Note from the requester

Version: 0.29.1

Grouped with referee-fault-scenarios (one design and tasks in conformance-referee's folder).

Builder's report (claude-opus-5-5), head 0c6cbaba on feat/conformance-referee:
- Tasks 1-7 done. Rust worker passed all 25 scenarios at once (~11 s); no judge loosened.
- Checks: cicada-conformance 34 unit + 1 self-test + 1 doctest; cargo test --workspace with PostgreSQL 4055 passed;
  examples docs 11; fmt, clippy workspace and crate all-features clean; cargo deny ok, no new crate in Cargo.lock;
  openspec validate strict; --help works; a worker that never calls exits 2.
- Not run: gate, E2E, skill tests.
- Departures to judge:
  1. A Rust actor's derived contract carries `$schema` and `title`, so its hash differs from fixtures/worker.json's
     app.hash; the self-test wraps ActorClient (`FixtureHash`) to register and lease with the fixture's contract and
     hash. The change loop will fix this in referee-in-gate by making the fixture's contract the Rust-derived one;
     the wrapper is acceptable for this change.
  2. ping, send and fail are judged under W4.
  3. renew uses TTL 3 s (decision 5), not 2 s from the scenario list.
  4. W11 token check on every call of every scenario.
  5. "Leasing goes on" = a lease request more than 0.5 s after the answer.
  6. complete-silent waits up to 12 s for the worker's own cut-off (cicada worker's limit is 10 s).
  7. The command line runs all scenarios at once (~25 workers together).
