---
id: flow-ended-at.code.1
kind: code
change: flow-ended-at
round: 1
base: db0e213d2aa642691b99abda07dc79b24460a254
head: 0f56e2700fa80d4159b405d39fe6ee523ff1575b
built-by: claude-opus-5-5
requested: 2026-12-13T03:54:34+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done flow-ended-at.code.1 <file>`.

## Note from the requester

Version: 0.37.0. BREAKING (FLOW_VERSION 2).

Built by a Claude builder on main db0e213d, head 0f56e2700fa80d4159b405d39fe6ee523ff1575b.

Builder's report, in short:
- Task 1: `FlowState::ended_at` (`endedAt`) set once in `ended()`, refused on a running or cancelling run.
- Task 2: `FLOW_VERSION` 2; ADR 0106 accepted with its index row; `wire_formats.rs` keeps `FLOW_HASH_OF_0_35_0` and
  pins `FLOW_HASH_OF_0_37_0`; fixture `flows.onboarding-0.35.json`; `an_upgraded_binary_takes_over(old, base, saved)`
  has a base-1 case.
- Task 3: the rustdoc notes.
- Task 4: snapshots, changelog (summary, BREAKING note, entries) and handoff committed; unticked only because the E2E
  classes `SampleExecutorTest` and `AgentRunDockerTest` have not run yet (Docker was held for another change's fix;
  they run before landing). The E2E code needed no change.
- Checks: fmt; workspace clippy -D warnings; --all-features clippy and tests of actors, agents, sample-service and
  examples (1532 passed); feature-builds.sh; cargo doc -D warnings; openspec validate --strict. `cargo test
  --workspace` with PostgreSQL: 4460 passed, 1 failed (the handoff's draft links, read by the link check; rewritten as
  code spans, `--test docs` then 11 of 11). Commit 9a8cea4b fails the snapshot test; 0f56e270 fixes it.
- Departures: `progress()` in `tests/flow.rs` leaves out `endedAt` and `assert_cancelled` checks it is set; three
  snapshots with stale descriptions deleted and recorded again.
- Docs: handed off, not blocked.

Do not run Docker or the E2E suite.
