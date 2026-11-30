---
id: worker-protocol-rules.code.1
kind: code
change: worker-protocol-rules
round: 1
base: fb9a5a059d7417b8db3258b721813b4e47159f7b
head: a5c0922a6216e4e89ad38632dc91691b69561739
built-by: claude-opus-5-5
requested: 2026-11-30T15:16:48+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done worker-protocol-rules.code.1 <file>`.

## Note from the requester

Version: 0.29.1

Builder's report (claude-opus-5-5), head a5c0922a on feat/worker-protocol-rules:
- Tasks 1-5 done. fixtures/worker.json with rules W1-W12 and conformance.probe (hash checked by an independent Python
  calculation too); two tests in crates/cicada/tests/fixtures.rs (rule ids vs ADR 0089, contract hash, registers on a
  memory store, message names compared as sets, start-up steps); the file-set test renamed from four to five;
  worker.json in package-fixtures.py, gate.py archives() and test_gate_release.py; a missing worker.json refuses
  packaging.
- Checks: fixtures 9 passed; cicada --all-features with PostgreSQL 1936 passed; script tests 133 passed; examples docs
  11; fmt and clippy -p cicada clean; openspec validate strict.
- Not run: gate, workspace tests, E2E. Departures: none.
