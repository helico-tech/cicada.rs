---
id: sandbox-door-usage.code.1
kind: code
change: sandbox-door-usage
round: 1
base: 1a6296fa7783c29590b143639db5cc56b188aca5
head: a6b186ed1741cc28070e65b2732184158828f232
built-by: claude-opus-5-5
requested: 2026-12-12T23:42:35+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-usage.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head a6b186ed1741cc28070e65b2732184158828f232, 4 commits on main 1a6296fa (main has since
moved only in openspec/changes/). sandbox-door-egress (cicada-sandbox, adds DoorUsage.egress with a default) was
built at the same time and is not landed yet.

Tasks: all 5. 1 the budget: HarnessSpec::ClaudeCode.budget, LlmBudget.max, the catalog's llm.budget refusals,
ResolvedLlm::new(config, model, budget). 2 the door's /out in the output store, Setup.usage, the doorRead step filling
RunEnd.llm with LlmUsage / LlmModelUsage (new src/usage.rs). 3 RunOutcome::BudgetExceeded through RunEnd::with_usage.
4 E2E. 5 changelog under 0.37.0 with a summary sentence, docs-handoff.md; run and container snapshots deleted and
recorded again at version 4.

Checks: fmt; clippy --workspace --all-targets -D warnings and cicada-agents --all-features; cargo test --workspace
with PostgreSQL 5103 passed; feature-builds.sh; openspec validate --strict; E2E AgentRunDockerTest: the final version
passed twice. The first E2E run failed: the door step took 133.7 s, the door's end did not come within 2 minutes, so
llm was empty; it ran beside a workspace clippy and a fresh image build (maybe a timing flake under load). No gate.

Builder's own numbers: the door's copy of /out keeps at most 16 entries and 2 MiB. No departure from the design. The
budget's one cap for the catalog departs from ADR 0097 parts 1 and 2; the design says so and the handoff notes it; no
new ADR written.

Breaking for library users: HarnessSpec::ClaudeCode gains budget; ResolvedLlm::new takes a third argument; RunOutcome
has a new variant. Docs: handed off, no blockers.

Please look at the 133.7 s door step: whether the door's end can take near 2 minutes in a normal run (the door's own
stop and grace, the doorEnd wait), and whether the E2E would flake at the batch gate.
