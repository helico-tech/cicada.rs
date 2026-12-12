---
id: flow-keep.code.1
kind: code
change: flow-keep
round: 1
base: 336880cdb45f0e21007357e33d628ee467bf5230
head: 8cc8acbe2ddcd4bbd3cda9ba2ade061534c1c89e
built-by: claude-opus-5-5
requested: 2026-12-12T10:06:42+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-keep.code.1 <file>`.

## Note from the requester

Version: 0.35.0

Builder (claude-opus-5-5) report, head 8cc8acbe2ddcd4bbd3cda9ba2ade061534c1c89e on feat/flow-keep (base 336880cd):

- Tasks 1-5 done, with the three findings in cicada-test and wire_formats.rs, version 0.35.0 everywhere,
  docs/openapi.json, CHANGELOG, docs-handoff.md. Every flow state saved since 0.17 decodes.
- Checks: fmt; clippy workspace -D warnings and --all-features for cicada-actors, cicada-test, cicada-examples,
  cicada-sample-service; cargo test --workspace with PG 4536 passed; --all-features tests of cicada-test,
  cicada-examples, cicada-sample-service 371 passed, cicada-actors all passed; examples doc, docs, skill pass; openspec
  validate strict. Not run: E2E SampleExecutorTest, gate.
- Departures and notes (please judge): Remove is sent with the flow's retry policy (F::retry()); a run with removes_at
  that later gets a flow Start keeps its removal (cancel_flow refuses a run found existing); the test host
  CancelOnlyHost in tests/flow.rs sets BASE_VERSION = FLOW_VERSION to keep simulating an old host on today's contract;
  new fixture examples/tests/fixtures/flows.onboarding-0.34.json (the 0.34 sample-service snapshot); ADR 0101's status
  is left to the loop (set to Accepted at landing).
- Note for the loop: container-follow, built at the same time, also opens 0.35.0 and its changelog section; merged at
  landing.
- Docs: handed off, no blockers.
