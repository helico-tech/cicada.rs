---
id: conformance-referee.code.2
kind: code
change: conformance-referee
round: 2
base: b777b814af17b5041c2fb3d55f1603d35e7052be
head: d5bc905d7319c7e900f07b1e4a160ddd8a25c79d
built-by: claude-opus-5-5
previous: 0c6cbabad64a5cfeda44a1ed304cb22ad47d8d37
requested: 2026-11-30T15:55:46+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done conformance-referee.code.2 <file>`.

## Note from the requester

Version: 0.29.1

Round 2 after fix round 1 (claude-opus-5-5), head d5bc905d on feat/conformance-referee:
1. W7: a call closed after the referee's stop counts as closed by the stop, not the worker (W7, complete-silent W4,
   renew-silent retry); W4 in complete-silent also fails with a completion still open at the stop. Unit test
   `a_call_closed_by_the_stop_is_no_cut_of_the_worker` (4619e9ff).
2. Ended = `sh` exited and the process group is empty (`kill -0 -<pgid>`); launcher test with a compound command that
   ignores TERM (a52ef72d).
3. `run` keeps scenarios in a JoinSet; main catches SIGINT/SIGTERM, drops the run, exits 130/143 without a report;
   `tests/interrupt.rs` runs the binary and checks the worker group is gone (68ed1f81). Exit codes 130/143 are the
   builder's choice (the spec defines 0, 1, 2).
Notes: self-test client 10 s per call; handoff caveats added (d5bc905d).
Checks: cicada-conformance 36 unit + self-test + interrupt + doctest; workspace 4058 passed; docs 11; fmt, clippy
clean; deny ok; openspec valid. The derived-contract hash issue is handled by referee-in-gate.
