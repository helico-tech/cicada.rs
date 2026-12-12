Verdict: not yet

## Blocking

B1. Decision 4 and "A missing secret" decide only a missing secret or store, not `Err(SecretError)` (a bad name, an I/O error). An `Err` in the step is retried, then fails the flow: no `RunEnd`. Decide it (I would: `notStarted`, `door`, with the error's text) and add it to the scenario.

B2. Two readings. Decision 3: "the settings' prefix with `door-`" (`agent-door-` or `door-agent-`? only the first meets the E2E teardown's `name=^cicada-rs-e2e-agent-`); "the run's id" (the run's key collides on a reused key: say the saved random id). Decision 4: "at most its `stop_grace` and 2 minutes" (sum or max?), and the run's answer when that wait passes.

## Notes

1. Upgrade: if `sandbox-door-catalog` ships alone, a run journaled with `Resolved.llm` meets the new `door` step on replay and fails for good. Ship both together, or key the step on a `Setup` field defaulting to false.
2. The pre-read runs on the flow's node, `inputs` on the place's node; `FolderSecrets` can differ there. Say every node hosting either type needs the secrets.
3. Spec: "Pools and cancel" holds pools "for the container's life"; a `notStarted` (`door`) gives them back; a cancel between `door` and `start` must stop the door (`on_cancel` keys on `start`). Name the new step ids.
4. `DoorFile` is not `JsonSchema`: keep the token and `ResolvedLlm` in the request, build `door.json` in `inputs`. Name the door type's version; list `EndReason::Door` in Breakage.
5. E2E: create and label the egress network; the fake `claude` retries `/ready` (the agent can start first). Handoff: the upgrade guide's "host `runs.door()`". The proposal's Decided and Findings are now `sandbox-door-catalog`'s.

## Questions

Q1. Release `sandbox-door-catalog` and this change together?

## Not checked

No build or test; the built `sandbox-door-budget`; Docker 28's answer to a create on a missing network.
