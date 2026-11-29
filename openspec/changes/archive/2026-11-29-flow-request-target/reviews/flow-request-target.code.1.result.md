Verdict: pass

## Blocking findings

None. Tasks 1-5 are ticked and in the diff. Every spec scenario has a test in `tests/flow_request.rs`. The outcome is only armed by the end turn (`ended`, flow.rs:2708, called from `settle` and `fail`) and sent in a later turn (`send_outcome`, flow.rs:2752). Every `Continue` on an ended, unreplied run sends it again. One caller per run is enforced (flow.rs:2719). A late Start replies in its own turn (flow.rs:2574). Correlation comes from the route, else the Start's. The 60-level output passes the 61-level reply check (test included). The departure holds: an independent create of an existing actor is a no-op in all stores (memory.rs:1002 rejects only child creates; PostgreSQL/SQLite use `ON CONFLICT DO NOTHING`). Version is 0.27.0 everywhere, contracts and hashes are regenerated, no protected docs are edited, and the handoff matches the code.

## Notes

1. Task 5 is ticked, but `gate.py run --e2e` has not run (builder's report). The sample-service contract changed, so it must run before landing.
2. flow.rs:2574: a Start with the same route to an ended run whose outcome is unsent does nothing. This fits the design, but sending the outcome, as a `Continue` does, would be simpler. Only a public `Continue` recovers it.
3. flow.rs:2724: the route is compared after the Start's correlation id is filled in. So the same wire route from the same actor, sent with another message correlation id, is refused for good as "another caller". And with no correlation id on either, the outcome takes the correlation id of whatever `Continue` sends it (for example a host poke).
4. No test runs `request_flow` with `Target::create` on a run that already exists. The `request_flow` rustdoc claim rests on core behaviour only.
5. flow.rs:2506 is 149 columns, against the 120 used around it.

## Not checked

I ran no tests or gate. I did not check the E2E or the PostgreSQL run. I did not compare the regenerated contract JSON field by field.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
