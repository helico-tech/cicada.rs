# Design

The door counts every answer at one price per token kind (`Price` in `crates/cicada-sandbox/src/door/mod.rs`,
`ModelPrices` in `crates/cicada-agents/src/llm.rs`), and the catalog's rule says to give each model its highest tier.
Claude Haiku 5.5 costs $0.10 input and $0.50 output for prompts up to 100K tokens and five times that beyond
(Anthropic's price page, 2026-12-13), so the rule counts a Haiku run at five times its bill, and a budget stops it at a
fifth of what it allows. `sandbox-real-run` found it; no prompt of its runs passed 100K. Version: 0.40.0.

## Decisions

1. **A second set of prices past a size.** `ModelPrices` and the door's `Price` gain `above`, optional:
   `{ tokens, input, output, cacheWrite5m, cacheWrite1h, cacheRead }`. An answer whose prompt (input, cache-write and
   cache-read tokens, as the price page counts a prompt) is above `tokens` is counted wholly at the step's prices; the
   server tool's request price and `contextTokens` stay the model's own. One step only: the page has none with two.
   Not taken: a factor past the size, as the long-context prices of earlier models were not one factor for every
   kind; a list of steps, more than any price has.

2. **Each answer by its own prompt.** The door picks the prices in its cost function from the usage it counts, so a
   cost so far, an answer's end and a cut answer agree: a cut answer that saw no input counts `contextTokens` as
   input, above the step on every model that has one, so it takes the step's prices, the worst case as today.

3. **The catalog checks a step.** `tokens` above 0 and below `contextTokens`; no step price lower than the model's
   own of the same kind, so a step only raises what the door counts. The rule in `LlmConfig`'s rustdoc becomes: give
   each model its prices, and a step where the price rises past a prompt size; without a step, the highest tier.

4. **The examples' prices.** `LlmConfig`'s rustdoc example and the E2E's `llm_section` get Claude Opus 5.5's prices
   ($4 input, $20 output, $5 and $8 cache writes, $0.20 cache read) and Haiku 5.5's step (100,000 tokens; $0.50,
   $2.50, $0.625, $1, $0.05); the guide's are the docs session's, through the handoff.

5. **The version.** `ResolvedLlm` holds the run's prices and is in the run's contract, so the snapshots change. An
   older node would read a resolved run with `above`, drop the step and count a long prompt at the low price, past
   the budget: `AGENTS_VERSION` rises to 6 and the version to 0.40.0 (**BREAKING**), as `sandbox-door-command` raised
   it to 5. The door's file writes `above` only when set, so an older door reads every file without it, and refuses
   one with it (its `deny_unknown_fields`), which ends the run `door`.

## Tests

`cicada-sandbox`: the door's cost of an answer within, at and past the size, its log line's `nanoUsd`, a cut answer
with and without input; a file with and without `above`. `cicada-agents`: the catalog with Haiku's step, the
refusals, the step carried to the door's file. E2E `AgentRunDockerTest` passes with the corrected `llm_section`.

## Breakage

**BREAKING**: `AGENTS_VERSION` 6 and the snapshots recorded again; `ModelPrices` gains a field (it is
`#[non_exhaustive]`, so no host code breaks); the door's `Price` is not, so a host's `Price` literal gains `above`
(named in the upgrade note); `Price` stays `Copy`. Handoff: the agents guide's LLM section (the step, the new rule,
Haiku's prices in its example), the upgrade note (the version, a door image of this release for a catalog with a
step).
