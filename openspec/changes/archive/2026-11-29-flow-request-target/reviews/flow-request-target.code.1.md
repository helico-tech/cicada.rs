---
id: flow-request-target.code.1
kind: code
change: flow-request-target
round: 1
base: 4989dd421daf65c16b8f84ce9181cb5b6b6aa2a1
head: 2afce18c161d3d4b113e3779e2f0377086f2c85e
built-by: claude-opus-5-5
requested: 2026-11-29T04:19:34+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-request-target.code.1 <file>`.

## Note from the requester

Version: 0.27.0 (BREAKING, with flow-ends in the same version)

Builder's report (claude-opus-5-5), head 2afce18c on feat/flow-request-target:
- Tasks 1–5 done, incl. the proposal's fix: when main code and cleanup both fail, the main reason is cut first so `; cleanup: …` stays visible. Contract: test flow fixture and flows.onboarding snapshot regenerated; the pinned hash in wire_formats.rs updated by hand.
- Checks: fmt, clippy -D warnings, openspec validate --strict; cargo test --workspace with PostgreSQL 3,820 passed 0 failed; --doc 53, --test docs 11, --test skill 18; new tests: 11 in crates/cicada-actors/tests/flow_request.rs, 2 unit tests in flow.rs. Gate not run yet (the lock was held by the change loop's gate run); the change loop runs it before landing.
- Departures: `request_flow` takes `Target<'a, FlowRun<F>, FlowState<F::Input, F::Output>>`, so `::<F>` works and `FlowState::new(input)` needs no `<_>`; a plain `&run` is not accepted — for an existing run, `Target::create` leaves it unchanged. A `Start` with the same route on an ended run does nothing even if the outcome is not sent yet; the armed or a public `Continue` sends it.
- Breaking: FlowMsg::Start variant; FlowState fields `reply`, `replied`; every flow contract changes (same version as flow-ends).
- Docs: handed off, no blockers.
