Verdict: not yet

**Blocking**

B1. design.md decision 6, "the door type's label": no such label. The actor labels each container `cicada.container.prefix` with the settings' prefix (`cicada-containers/src/actor/mod.rs:835`). Sharing the prefix, an agent-type `OrphanWatch` reports every door as an orphan, a door-type one every agent, and `AgentRuns::archiver` stores door logs that nothing deletes. Fix: a prefix of its own for the door (`<prefix>door-<id>`), and a scenario.

B2. Decision 6, "a missing egress network ... notStarted at once": not buildable in the named crates. Docker's 404 at create is `Other` (`docker/map.rs` `kind_of`), retried to `runtimeErrors`; a job sees no create error; the fake checks no attached network. Add `cicada-containers` to Crates, or drop "at once" (my pick: the run waits for the agent first).

B3. Size: ~7 tasks, three behaviours, four specs. Split off `sandbox-door-catalog` (LLM section, `ResolvedLlm`, `llm.*` rules, `defaultModel`, `SecretStore`; cicada-agents only). ADR 0083 lets one builder take both.

**Notes**

1. The door's timeout, limit + 30 min, is shorter than the agent's possible life (a 35-minute create turn; `END_ROOM` is 90). Use limit + `END_ROOM`.
2. If `Catalog::check` refuses `llm.missing` (the agent-spec scenario's reading), the doctest at `docs/guide/agents.md:89-97` breaks; name it in the handoff. For a host's policy, decide it inside the journaled `check` step.
3. `ResolvedLlm` lacks the model the run file gets. "The door's CPU and memory limits, the catalog's defaults" reads two ways.
4. Upgrade: an in-flight claudeCode run's journal has `start` where new code calls `door`; replay refuses it for good. Name it, or run the step only when `Resolved.llm` is set.
5. The URL rule (`upstream_base`) is behind feature `door`, which cicada-agents leaves off. The proposal's findings (top-tier prices, betas, haiku, 128000) have no home.

**Questions:** none.

**Not checked:** no build or tests; Docker's 404 and DNS behaviour from memory; sandbox-door-budget's code.
