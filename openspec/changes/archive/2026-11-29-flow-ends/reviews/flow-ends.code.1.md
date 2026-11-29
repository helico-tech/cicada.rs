---
id: flow-ends.code.1
kind: code
change: flow-ends
round: 1
base: f28c20a0e2dc3b90ad02e57d3135c08467cb36a8
head: 08e5328a973bcc134f4f282888f7e46bac8ee298
built-by: claude-opus-5-5
requested: 2026-11-29T03:04:35+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-ends.code.1 <file>`.

## Note from the requester

Version: 0.27.0 (BREAKING; 0.26.0 was released from f28c20a0 before this lands)

Builder's report (claude-opus-5-5), head 08e5328a973bcc134f4f282888f7e46bac8ee298 on feat/flow-ends, rebased on main f28c20a0:
- Tasks 1–5 done. Version 0.27.0 in the workspace, both skills, plugin and openapi.json; CHANGELOG `0.27.0 — unreleased` above the dated 0.26.0.
- Checks: fmt, clippy -D warnings; cargo test --workspace with PostgreSQL 3,805 passed 0 failed; --doc 53, --test docs 11, --test skill 18; openspec validate --strict; gate: full and E2E pass of 08e5328a973b (E2E 63 passed).
- Departures: a flow-events spec delta (the scenario "Failure after publication" said a host recovers a failed run with Continue, no longer true for flow-code errors), accepted by the change loop. Six old tests that stalled a run with a step error now stall it with a panic; event, flow_events and flow_onboarding tests expect the failed end. A failure reason over 1,000 characters is not refused when a state is read back; only the schema limits it.
- Breaking: type Output on every Flow impl; FlowState::<_>::new where nothing pins O; FlowStatus::Failed; no Failed notice or dead letter for a flow-code failure; every flow contract hash changes.
- Docs: owner fixes integrated: actors.md, architecture.md, upgrading.md from 74e42cad, folded into 1920c382; the change loop checked they equal 74e42cad.
