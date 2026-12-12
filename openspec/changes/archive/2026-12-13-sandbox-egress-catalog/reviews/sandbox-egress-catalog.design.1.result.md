Verdict: not yet

## Blocking

B1. The marks never reach the run (design.md, decisions 4-5). `Catalog::resolve` builds the union and drops it, and `Resolved` gains only `egress`. agent-inputs' design (decisions 2-3) records the run's marks in `/cicada/run.json` and judges stored inputs' marks in the run, after the policy, where the store can be read. With a host's own policy there are no marks at all. Fix: add `Resolved.marks` (each mark and its parts) and make the rule a public function that the run can call again.

B2. One profile can hold all three marks (decision 3). A profile with a `private = true` entry reaches the internal network but defaults to `[untrusted, exit]`. Fix: count it `private` by default, with a test and a scenario.

## Notes

1. `ResolvedEgress.hosts` is in `Resolved`, which derives `JsonSchema` and is in the contract. `EgressHost` has no `JsonSchema`. Mirror it, as `ModelPrices` is mirrored.
2. Name the rule for a bad profile name. Place `egress.unknown` and `trifecta` in the rules order (policy.rs; list the agents.md:121 change in the handoff).
3. "A profile is always a way out": only a mount marked `untrusted` can bring "untrusted content". The THEN should be the refusal.
4. Compare the LLM upstream by name only, on any port.
5. The checkout test adds nothing, since `checkout.mount` already puts its mount in `mounts`. "BREAKING": no existing catalog or spec changes.

## Questions

- Q1. Inputs by value and skills count as none, like the prompt (my pick: say so)? Or add a spec field that can only add `untrusted`?
- Q2. Does the rule cover `command` runs? It refuses ADR 0097's setup run with network and a private mount. My pick: yes, and the guide says what to mark.

## Not checked

No build or tests. sandbox-door-usage, ADR research appendix.
