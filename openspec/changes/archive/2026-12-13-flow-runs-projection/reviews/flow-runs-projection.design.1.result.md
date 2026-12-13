Verdict: not yet

Blocking

1. The `FLOW_VERSION` raise is a breaking contract change written as additive (design "Version", proposal "Impact"). As 0.35.0's upgrade section says: `FlowState` is a pub struct without `#[non_exhaustive]`, so literals and full patterns need `ended_at`, and hosts re-record flow snapshots; the batch becomes a minor release. It rewrites `crates/cicada-agents/tests/contracts/test.agent-run.json` and `sample-service/tests/contracts/{e2e.flow,flows.onboarding}.json`; `docs/reference/contracts` holds no flow. The Crates line lacks `cicada-agents` and `cicada-sample-service`, so `status.py` may pair it with an agent change rewriting the same snapshot. AGENTS.md wants an ADR for a wire-format change; ADR 0093 was one for a like field. Fix all four.
2. Two behaviours (two spec requirements: one breaks every flow type, one is additive). Split: `flow-ended-at` (item 1, plus an upgrade test from a base-version-1 registration; `flow_onboarding.rs` covers base 0 only), then `flow-runs-projection`; one builder (ADR 0083).
3. `waiting` disagrees: design decision 3 says "an open wait or a sleep", the spec "open wait", and `FlowState::open_wait()` skips sleeps. A sleep that ended while the next step retries stays the last entry, so the row says waiting and no scan fixes it. Use `open_wait()`.

Notes

1. `VERSION` is Cicada's constant: a host that drops a type from `FlowRuns::of` keeps its rows (the lag reads named types only; removal is refused while declared). Rustdoc gives the way out.
2. A named type that is no flow fails every actor; version 1 never completes. A typed `FlowRuns::new().flow::<F>()` rules it out.
3. Undecided: does the state check refuse `endedAt` on a running run, as `removesAt`?
4. Handoff misses `skills/cicada/SKILL.md` routing `examples/src/flow_runs.rs` (the skill test fails without it) and `docs/architecture.md`'s flow row.
5. Format of `startedAt`/`endedAt` (RFC 3339, as `at`?) unstated.

Questions: none.

Not checked: nothing built or run; ADRs 0100 and 0102 read only through the changes; the load of one projection write per flow commit.
