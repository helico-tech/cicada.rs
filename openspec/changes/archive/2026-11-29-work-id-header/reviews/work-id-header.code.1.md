---
id: work-id-header.code.1
kind: code
change: work-id-header
round: 1
base: 23b0c34fc8287361bef100c64644a16ef0858e2e
head: 2e181a2e0464303443aab51b68410ad9f392da5e
built-by: claude-opus-5-5
requested: 2026-11-29T05:39:40+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done work-id-header.code.1 <file>`.

## Note from the requester

Version: 0.27.0

Builder's report (claude-opus-5-5), head 2e181a2e0464303443aab51b68410ad9f392da5e on feat/work-id-header:
- Tasks 1–3 done; task 4 unticked only because the gate stayed busy (the change loop's E2E run held the lock); the change loop runs the gate before landing.
- Checks: cargo test --workspace with PostgreSQL 3827 passed 0 failed; fmt, clippy -D warnings, openspec validate --strict; --doc 53, --test docs 11.
- Departures: the worker parity test uses the existing harness with a scripted source (`Scripted`), as the design names; the error type is a new `HeaderNameError`; the container actor's correlation note goes to docs/guide/containers.md in the handoff (the actors guide has no container section).
- Breaking: none; scheduler deliveries and container outcome/progress messages now carry a correlation id where they had none; no contract changes.
- Docs: handed off, no blockers.
