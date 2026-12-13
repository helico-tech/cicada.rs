# Docs handoff for sandbox-door-usage

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A Claude Code spec may ask a budget of its own, bounded by the catalog; the run reads what its door counted into its
end, and ends `budgetExceeded` when the door refused for the budget and the agent then failed or gave no valid result.

Public items (all `cicada-agents`):

- `HarnessSpec::ClaudeCode` gains `budget: Option<u64>`: in JSON `"budget": 2.5`, USD of at most 6 decimal places, read
  by the door's own rule; 7 places or a negative amount fail to parse. **BREAKING** for code that builds the variant
  field by field.
- `LlmBudget` gains `max: Option<u64>` (`"budget": {"default": 5, "max": 10}`); `LlmBudget::new(default)` sets none.
- `ResolvedLlm::new(config, model, budget)`: the third argument is the spec's budget in micro-dollars, or `None` for
  the section's `default`, under the catalog's rule. **BREAKING** for a host's own policy that calls it.
- The refusal rule `llm.budget` (the catalog's, after `llm.model`): a budget of 0, over `max`, or over `default` when
  the section has no `max`. `Catalog::new` fails with the entry `llm.budget` when `max` is under `default`.
- `RunEnd.llm: Option<LlmUsage>`, and the types `LlmUsage` (`requests` per endpoint, `refusals` per rule, `models`,
  `costNanoUsd`, `budgetExceeded`) and `LlmModelUsage` (`inputTokens`, `outputTokens`, `cacheWrite5mTokens`,
  `cacheWrite1hTokens`, `cacheReadTokens`, `serverToolRequests`, `costNanoUsd`).
- `RunOutcome::BudgetExceeded` (`budgetExceeded`; `RunOutcome` is `non_exhaustive`).

Behaviour:

- The door's container keeps its `/out` in the host's output store under its own container name
  (`<prefix>door-<id>`, at most 16 entries and 2 MiB), and it goes away as the agent's outputs do.
- After the door's end, the run's new step `doorRead` reads `/out/usage.json` (at most 1 MiB, a store error tried three
  times a second apart) into `RunEnd.llm`, also on `noEnd`. A missing file (as when the door's end did not come within
  2 minutes), one too large, not a door's usage or of another `format` than 1 leaves the end without `llm`, and is
  logged once as a warning.
- `budgetExceeded` replaces only `failed` (`programFailed`) and `invalidOutput`, how Claude Code meets the door's 403;
  it keeps every other field of that end (`code`, `kind`, `message`, `logTail`, `usage`, `session`, `model`, `outputs`,
  `lastSeq`, `changes`, `llm`) and has no `reason`. Every other end keeps its outcome and reason, its `llm` saying
  `budgetExceeded`: `completed`, as its result is valid, and `failed` for `container` (such as out of memory), `door`,
  `noEnd` and the rest.
- `RunEnd.usage` is Claude Code's own report; `RunEnd.llm` is the door's, the one the budget bounds.
- A run set up before this change (its saved `setup` has no `usage`) reads no usage.

Proven by: in `crates/cicada-agents/tests/llm.rs` `a_budget_within_the_maximum_is_the_runs`,
`a_budget_of_0_or_above_the_maximum_is_refused`, `a_budget_of_7_places_fails_to_parse`,
`a_maximum_below_the_default_fails_the_catalog` and `a_hosts_budget_through_resolved_llm_new_has_the_same_rule`; in
`crates/cicada-agents/tests/run.rs` `the_ends_llm_is_what_the_door_counted`,
`no_readable_usage_file_leaves_the_end_without_llm`, `a_store_error_in_the_usage_read_is_retried`,
`a_run_set_up_before_the_usage_does_not_read_it`, `a_spent_budget_ends_budget_exceeded`,
`a_completed_run_past_its_budget_stays_completed` and `another_failure_past_the_budget_keeps_its_reason`; the unit
tests of `src/usage.rs` and, in `src/end.rs`, `a_spent_budget_replaces_program_failed_and_invalid_output` and
`a_spent_budget_keeps_every_other_end`; the contract snapshots `tests/contracts/test.agent-run.json` and
`test.agent-container.json`; and the E2E step `a_claude_code_runs_door_answers_on_its_run_network_only` of
`AgentRunDockerTest`, whose run's `llm` holds the fake `claude`'s refused path and wrong token. No guarantee row
changes; no doctest, link or skill route breaks.

## 1. The budget in the spec, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the bullet on `harness`.
**Text.** "`harness` is `{"kind": "claudeCode", "model"?, "maxTurns"?, "budget"?}` or `{"kind": "command", "argv"}`.
`budget` is what a Claude Code run may spend on the LLM, in USD with at most 6 decimal places (`2.5`); without it the
run gets the catalog's default."
**Caveats.** The budget is one cap for the whole catalog, not per group of authors as the limits are (a departure from
ADR 0097 parts 1 and 2, decided in the change loop); a host that wants one per group wraps the catalog in its own
policy.

## 2. The catalog's budget, for the agents guide

**Where.** `docs/guide/agents.md`, wherever the LLM section of the catalog is described (the handoffs of
`sandbox-door-catalog` and `sandbox-door-llm` propose it), and the list of refusal rules.
**Text.** "`budget` has a `default`, what a run gets when its spec asks none, and an optional `max`, the most a spec
may ask; without `max` a spec may ask at most `default`. A `max` under `default` fails the catalog
(`llm.budget`). The catalog refuses a spec's budget of 0, over `max`, or over `default` without `max`, with the rule
`llm.budget`. A host's own policy gives the spec's budget to `ResolvedLlm::new(config, model, budget)`, which applies
the same rule." In TOML: `budget = { default = 5, max = 20 }`.
**Caveats.** Amounts are read exactly to the micro-dollar; 7 places fail to parse.

## 3. The door's usage and `budgetExceeded`, for the agents guide

**Where.** `docs/guide/agents.md`, `How a run ends`: the outcome table, the paragraph after the reasons ("Every run
whose container started also has …"), and the bullet "`RunOutcome` and `EndReason` are `non_exhaustive`".
**Text.**

- A table row: "| `budgetExceeded` | The run's door refused a request for the budget, and the program then failed or
  gave no valid result | Every field of the `failed` (`programFailed`) or `invalidOutput` end it replaces but `reason`;
  `llm` |".
- After the paragraph on `outputs` and `usage`: "A Claude Code run with a door also has `llm`: what its door sent and
  spent, read from the door's `/out/usage.json` once the door ended. It holds the `requests` per endpoint, the
  `refusals` per rule (`token`, `path`, `model`, `budget`, …), each model's tokens, server-tool requests and cost in
  nano-dollars, the total `costNanoUsd`, and `budgetExceeded`. `usage` is Claude Code's own report; `llm` is the door's,
  the one the budget bounds. When the door's file is missing or cannot be read, as when the door did not end within
  2 minutes of its stop, the end has no `llm`, and the node logs a warning."
- Replace "A later release adds an outcome for a run over its budget." with: "`budgetExceeded` replaces only a
  `failed` (`programFailed`) or `invalidOutput` end: a run that completed keeps `completed`, and a run that failed for
  another cause (out of memory, its door, no end) keeps that reason; in both, `llm.budgetExceeded` says the door
  refused for the budget."
**Caveats.** The cost is the door's count, not the bill: it is never lower than the bill while the run uses no server
tool, and an estimate that can be low with one. A spent budget is not reached in the E2E (no upstream there); the
door's own tests refuse past the budget.

## 4. Versions

**Where.** `docs/guide/agents.md`, `Versions`.
**Text.** `AGENTS_VERSION` is 3 since 0.37.0 (already raised in this release by `sandbox-network`): this change
adds the spec's `budget`, `RunEnd.llm` and `budgetExceeded` to that version; no further raise.

## Blocking

None.

## Status

Base: `main` at `1a6296fa`. Checks run on this branch, all passing: `cargo fmt --all --check`, `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo clippy -p cicada-agents --all-targets --all-features -- -D
warnings`, `cargo test --workspace` with PostgreSQL (5103 passed, 0 failed), `bash scripts/ci/feature-builds.sh`,
`openspec validate sandbox-door-usage --strict`, and the E2E class `AgentRunDockerTest` on Docker 29.4 (three passing
runs; an earlier run, alongside a workspace clippy, saw the door's end come later than 2 minutes, so the end had no
`llm`). All text above is proposed; no protected file was edited.
