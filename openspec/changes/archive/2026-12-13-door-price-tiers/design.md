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
   1-hour cache-write tokens, as today, above the step on every model that has one, so at the step's 1-hour price,
   the worst case (round 1, B1). An answer that reports `iterations` is judged on the sum the door counts, which can
   only count high.

3. **The door checks a step, and so the catalog.** `DoorFile::check` (`check_llm`) refuses a step whose `tokens` is 0 or
   not below `contextTokens`, whose price of a kind is lower than the model's own (a step only raises what the door
   counts), or whose price has more than 6 decimal places; the door exits 2 on it, and the catalog and a host's
   `ResolvedLlm::check` refuse it through the same check (round 1, B2). The API: a `PriceStep` type in `cicada-agents`
   (`#[non_exhaustive]`, with `new`) set by `ModelPrices::above(step)`, and the door's `Step` on `Price`; both fields
   `serde(default)` and written only when set, so runs saved before 0.40.0 still read. The rule in `LlmConfig`'s and
   `Price`'s rustdoc becomes: give each model its prices, and a step where the price rises past a prompt size; without a
   step, the highest tier.

4. **The examples' prices.** `LlmConfig`'s rustdoc example and the E2E's `llm_section` get Claude Opus 5.5's prices ($4
   input, $20 output, $5 and $8 cache writes, $0.20 cache read; a cut on it then counts about $10.56, not $13) and Haiku
   5.5's step (100,000 tokens; $0.50, $2.50, $0.625, $1, $0.05); the guide's are the docs session's, through the
   handoff.

5. **The version.** `ResolvedLlm` holds the run's prices and is in the run's contract, so the snapshots change. An
   older node refuses a resolved run with `above` (`ModelPrices` refuses unknown fields), so its claim fails instead of
   running: `AGENTS_VERSION` rises to 6 and the version to 0.40.0 (**BREAKING**), as `sandbox-door-command` raised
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

## Design review

Round 1 (`door-price-tiers.design.1`, not yet): B1 a cut answer counts as 1-hour cache writes at the step's prices;
B2 the door's own check refuses a bad step, which the catalog uses. Notes taken: the "$13" and `Price`'s rule, the
API (`PriceStep`, `ModelPrices::above`, `serde(default)`), decision 5's reason, `iterations`, and the E2E bound left
out. No second round: the fixes are the text of two decisions and one scenario.
