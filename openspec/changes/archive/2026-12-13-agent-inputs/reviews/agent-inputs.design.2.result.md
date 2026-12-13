Verdict: not yet

## Blocking

1. **Marks grow without bound along a chain** (design.md, decision 3 (5)). Each brought part is `input <name>: <part>`, and `Marks::add` drops only equal strings. A spec may name one file under 16 names, so each run in a chain multiplies its producer's parts by 16 (five runs: 65 536 parts, about 25 MB) in the record, the saved check and the container's state; no state size limit stops it. Fix: a stored input adds one part per mark, `input <name>`; the record keeps the run's own parts, so at most its parts plus 16.
2. **A record that is there but unreadable** (decisions 2 and 3 (2)): not parsed, too large, of an unknown form. Not decided. Refuse it (I'd pick `input.outputs`), read it only when the listing shows it under a cap, as `end.json` is (64 KiB), give it `format: 1` like `end.json` and `usage.json`, and add the scenario.
3. **Proposal and design disagree.** proposal.md Impact says "`AGENTS_VERSION` rises", and its finding says 1 to 2; decision 6 says it stays at 3. "Findings to take" holds the transcript `failed`-event fix, which design and specs never take; it is a second behaviour in `route.rs`. Move it to a proposal that owns that area, or design it with a scenario.
4. **Container error paths without a scenario** (specs/container-actor): an actor without a store (in the requirement) and a file of another size (decision 5).

## Notes

- `Crates:` misses `cicada-e2e`; the E2E step lives in `e2e/tests/suite/agent_run_docker.rs`, and status.py pairs builds by that line.
- `inputBytes` must go in `PartialLimits` too (the spec's and the groups' maxima). Say whether 0 is allowed (`outputBytes` refuses 0), and what `Limits::new` sets.
- Say where the run's new rules come relative to `llm.*`, `egress.invalid` and `tool.invalid` (the `Refusal` table lists rules in check order), and where the copies' sizes are saved between `check` and `start`.
- `inputUnavailable` also ends a run with no stored inputs when the record write fails; a reason named for the store reads better. Hosts that list a run's files now see `/cicada/run.json`: add a handoff line.
- Scenarios worth adding: `exit` does not pass on; a chain C, B, A.

## Questions for the owner

None.

## Not checked

No build or tests run. The round-1 report not read. Of docs/architecture.md, only the agents and containers rows.
