Verdict: not yet

## Blocking

1. **An LLM section on a `command` spec.** The agent-run delta says the run "SHALL check the section it has". Design decision 5 says a `command` spec "ignores" it. So does a bad section refuse a command run, or not? Also, `sandbox-door-container` starts a door whenever the saved `Resolved` has `llm`, so a host policy's `llm` would give a command run a door. Fix: save no `llm` for a `command` spec, check nothing, and add a scenario. Also say which rule a spec's `model` gets under a catalog without `llm`: `llm.model` or `llm.missing`.

## Notes

1. **Release together.** If this ships alone, runs save `llm` and `start` with no `door` step. The next change's door step then lands where the journal has `start`. A mismatched step fails the flow for good (`flow.rs`). Ship both in one release, or let the next change mark its own runs.
2. **Upgrade.** Add a scenario: a run checked before the upgrade has no `llm`, gets no `llm.missing`, and keeps the spec's model. The handoff should also name the upgrade guide: `AGENTS_VERSION` rises, and a host's own policy must set `Resolved.llm`.
3. **Unnamed public types.** Name the micro-dollar price, budget, door-limits and config types, and the arguments of `ResolvedLlm::new`. Run `check_runtime_name` on the door's image, and refuse an empty `keySecret` or `egressNetwork`.
4. **Convert micro-dollars by dividing by 1e6.** Multiplying by 1e-6 gives extra decimal places for 611,370 of the first 2 million amounts. `decimal` refuses those, and a journal entry that does not decode fails the flow.
5. **Size.** `SecretStore` is a second behaviour, and nothing reads `with_secrets` yet. Move `with_secrets` to `sandbox-door-container`. "Without blocking for long" cannot be tested.

## Questions

None.

## Not checked

No build or tests. `sandbox-door-budget` was read only for `DoorFile`, `decimal` and `upstream_base`.
