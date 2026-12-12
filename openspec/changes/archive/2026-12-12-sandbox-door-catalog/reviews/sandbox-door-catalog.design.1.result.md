Verdict: not yet

## Blocking

1. **The run file's model.** Decision 3 says `ResolvedLlm.model` is "the one the run file names", and the proposal says a spec without a model "runs the catalog's default model". But `AgentContainer::inputs` (container.rs) writes the spec's model, unchanged here: two readings. Claude Code's own default is `claude-opus-5-5` (sandbox-door's recording.md); if the catalog does not price it, the door refuses every request. Fix: `inputs` writes `resolved.llm.model` (the spec's model when there is no `llm`), with a scenario, a test and the rustdoc of `HarnessSpec::ClaudeCode.model`.
2. **A host's own policy.** The run refuses `llm.missing` for any policy, but `llm.model` and the door's check run only in `Catalog`. How a host's policy builds `ResolvedLlm` is not said; a bad one (a model with no price, a bad upstream) fails only once the door runs. Fix: `ResolvedLlm::new`, and the run's `check` step runs the same LLM check for every policy, with a rule and a scenario.
3. **`SecretStore` has no requirement** in the spec delta. Add scenarios: missing file `None`, bad name an error, `Debug` no bytes. Over 5 tasks: split it out.

## Notes

1. `DoorFile::check` is already outside the `door` feature; only `upstream_base` is inside, on `reqwest::Url`, so it needs a `url` dependency. Reuse sandbox-door-budget's `usage::decimal` for amounts.
2. Name the JSON form of amounts.
3. `llm.image` as a key of `images` lets a spec run the door's image; inline it. `doorLimits` lack floors.
4. Say why `SecretStore` is sync (ADR 0097 sketches async) and that `get` must not block.
5. `llm.missing` belongs in `agent-run`; add an out-of-scope list; the Breakage "literal" line is moot (`#[non_exhaustive]`); the handoff names the `cicada-agents` row of `docs/architecture.md`.

Questions: none.

Not checked: no build or tests; ADRs 0083 and 0100 not reread; sandbox-door-budget read only for `DoorFile` and `decimal`.
