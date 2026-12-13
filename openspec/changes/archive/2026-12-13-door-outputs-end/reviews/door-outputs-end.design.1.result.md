Verdict: not yet

## Blocking

B1. Decision 2 has two branches, and the second is not written (design.md). By releasing.md, `status.py` says `release now` once `run-record-not-started` lands while no change is ready or in build. This change is only described, so that is likely. Then it needs `AGENTS_VERSION` 5. But no spec delta changes "The agent types' version is 4", and the handoff leaves out `Versions` and the upgrade note. My pick: write the tasks before `run-record-not-started` lands, so 0.38.0 holds both, and drop the 5 branch. Else add a MODIFIED version requirement and those handoff lines.

## Notes

1. Decision 1's "Not taken" names the wrong race. No archiver takes a door (`AgentRuns::door` rustdoc). The real race is the door's container actor still collecting when its end did not come within 2 minutes. A host that deletes by `doorOutputs` right then, or after `noEnd`, meets it too. Name that in the rustdoc.
2. Handoff gaps: the guide's door bullet "goes away as the agent's outputs do" (agents.md, about line 565). Also the upgrade note: runs that ended before 0.38.0 do not name their door's outputs, at `<prefix>door-<id>` beside `<prefix><id>`.
3. Not weighed: only document that derivation. I prefer the field, but say why.
4. A run that fails for good after its door request has no end, like a cancel. Name it in decision 3. No test covers the `notStarted` (`container`) end with a door.
5. The proposal still offers "or removes them" and has no BREAKING line.

## Questions for the owner

Q1: if 0.38.0 ships first, accept 0.39.0 with `AGENTS_VERSION` 5, or hold the release? My pick: hold.

## Not checked

No build or tests run. `openspec validate --strict` passed. Did not check host types that embed `RunEnd`.
