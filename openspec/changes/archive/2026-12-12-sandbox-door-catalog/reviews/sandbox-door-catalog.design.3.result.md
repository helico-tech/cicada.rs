Verdict: not yet

## Blocking

B1. design.md, decision 1 and Tests: the door image's "name checked with `check_runtime_name` as the agents' images are". `Catalog::new` uses that check on an image's `runtime`. `ImageConfig` has no name, and every real reference (`registry.example.com/agents/door@sha256:…`) fails the check. Read literally, every door image is refused. Fix: "its `runtime`, when set, checked with `check_runtime_name`; its `reference` not empty".

B2. Decision 3: "the model's prices" also reads as the run model's price only. The door lets through only the models in its `prices`, so it would refuse the subagent's `claude-haiku-5-5` (decision 7). ADR 0097 part 7 lets through "the catalog's models". Fix: `ResolvedLlm` carries every model's prices. The spec's model picks the main model only, and the budget bounds the rest.

## Notes

1. `egressNetwork` by `check_runtime_name`: the message says "runtime", and it refuses `.`, which Docker network names allow. Name the entry `llm.egressNetwork` in the error.
2. `keySecret` is only checked as not empty, but `FolderSecrets` refuses `anthropic/key`, so the catalog loads and every run then fails. Check it with the folder's rule at load, and say a name has at least one character.
3. `tests/run.rs` (`the_container_is_a_hardened_child_with_the_runs_inputs`) runs `claudeCode` under a catalog without `llm`, so it will now be refused. The tasks should add `llm` to the test catalog. The amounts need `schemars(with = "f64")`, or the contract snapshots say integer.
4. `LlmBudget.max` has no reader before `sandbox-door-usage`. Adding it there as an optional field breaks nothing.
5. The recording is at `openspec/changes/archive/2026-12-12-sandbox-door/recording.md`. The handoff should say `models` keys are full model IDs: an alias such as `opus` passes `llm.model`, then the door refuses it.

## Questions for the owner

None.

## Not checked

No build or tests. Docker's network-name rule is from memory. Not checked: how PostgreSQL keeps journal numbers. Earlier rounds' reports not read.
