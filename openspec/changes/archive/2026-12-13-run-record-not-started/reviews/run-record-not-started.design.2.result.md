Verdict: not yet

## Blocking

B1. Decision 4 (the rolling upgrade) is wrong, and no spec scenario covers the upgrade. When a 0.37.0 node replays a journal that holds `forget`, it returns before reaching that step. `settle` (`crates/cicada-actors/src/flow.rs`) then refuses with `HandlerError::permanent`. By ADR 0080 that fails the `Continue` for good, and the run stays in its phase until a public `Continue`; no node takes the turn again. Because the version is unchanged, both node versions claim the run (ADR 0100). The run stays `running` or `cancelling`, and its caller gets no end. Fix: raise `AGENTS_VERSION` to 4, so older nodes stop claiming (ADR 0100). Name the contract snapshots and the guide's "Versions" section, and add an upgrade scenario.

## Notes

1. spec.md: "in a step after its last one" can be read two ways. Say "as the last step of its path and of its cleanup".
2. `on_cancel` also runs after the main code fails for good, so `forget` runs for failed runs too. The spec says only "cancelled".
3. Naming the outputs of a run that did not start now gives `input.outputs` instead of `input.missing`. Say so in the design and the handoff.
4. Two leaks remain; name them as accepted: a record write that landed but answered an error (`outputsUnavailable`), and a check step run again that answers refused.
5. Out of scope, already true today: the door's outputs under `{prefix}door-<id>` are never named by `RunEnd::outputs`. A host that deletes by `outputs` keeps them forever. This change's `container` path leaves them too. Add a line to a later proposal.

## Questions

Q1. Raise `AGENTS_VERSION` in 0.37.1 (my pick), or keep it and accept runs that need a manual `Continue`?

## Not checked

No build or tests run; round 1's report not read; how `FakeRuntime` gives a `notStarted` create.
