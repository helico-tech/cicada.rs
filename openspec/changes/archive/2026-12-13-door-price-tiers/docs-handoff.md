# Docs handoff for door-price-tiers

Version: 0.40.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A model's prices in the catalog's LLM section may name a step, `above`: a prompt size `tokens` and the five token
prices past it (`input`, `output`, `cacheWrite5m`, `cacheWrite1h`, `cacheRead`). The door counts each answer by its own
prompt, its input, cache-write and cache-read tokens together: above `tokens`, all its tokens at the step's prices;
at or below, at the model's own. A server tool's request price (`serverToolRequest`) and the context window
(`contextTokens`) stay the model's own. The cost so far (for the budget), an answer's end and a cut answer agree: a cut
that saw no input counts `contextTokens` as 1-hour cache writes, so at the step's `cacheWrite1h` when the context window
is above the step. An answer with `iterations` is judged on their sum, which can only count high.

The door refuses at start (exit 2, the cause on stderr) a step whose `tokens` is 0 or not below `contextTokens`, whose
price of a kind is lower than the model's own, or whose price has more than 6 decimal places; the catalog and
`ResolvedLlm::check` refuse it by the same check ("the door would refuse it: door.json's price of claude-haiku-5-5 has
above.input …"). A step with the model's own prices passes.

Claude Haiku 5.5 (Anthropic's price page, 2026-12-13): $0.10 input, $0.50 output, $0.125 and $0.20 cache writes,
$0.01 cache read up to 100,000 tokens of prompt; past it $0.50, $2.50, $0.625, $1 and $0.05. A Haiku cut that saw no
input counts 1,000,000 × $1 + 128,000 × $2.50 = $1.32.

Public items: new `cicada_agents::PriceStep` (`#[non_exhaustive]`, `PriceStep::new(tokens, input, output,
cache_write_5m, cache_write_1h, cache_read)` in micro-dollars), `ModelPrices::above` (the field, and the setter
`ModelPrices::above(step)`); new `cicada_sandbox::door::Step` and the field `Price::above`. `AGENTS_VERSION` is 6.
Rustdoc changed: `LlmConfig` (the rule, the example with Haiku's step, the cut's cost $10.56 and $1.32),
`ModelPrices`, `ResolvedLlm::check`, `AGENTS_VERSION`, `Price`, `DoorFile`, `DoorFile::check`, the `door` module.

Proven by `an_answer_is_counted_at_the_step_only_when_its_prompt_is_above_it`
(`crates/cicada-sandbox/src/door/usage.rs`), `an_answer_is_counted_at_the_step_only_past_its_size_and_logged_so`,
`a_cut_answer_is_counted_by_its_own_prompt`, `a_price_reads_and_writes_its_step_only_when_it_has_one` and
`a_bad_config_exits_2_before_it_listens` (`crates/cicada-sandbox/tests/door.rs`); `a_models_step_reaches_the_run`,
`a_step_the_door_refuses_fails_the_catalog` and `a_hosts_step_through_resolved_llm_new_has_the_same_rule`
(`crates/cicada-agents/tests/llm.rs`); `a_claude_code_run_starts_its_door_before_its_agent` and
`the_run_and_its_container_have_their_contracts` (`tests/run.rs`); the rustdoc example of `LlmConfig`; on Docker,
`AgentRunDockerTest`, whose LLM section now prices Opus 5.5 at its own prices and Haiku 5.5 with its step, so the
suite's door image reads a step. No guarantee row changes; no doctest of the guides breaks.

## 1. The `models` field

**Where.** `docs/guide/agents.md`, `The LLM section`, the bullet `models`.

**Text.** Add: "and, from 0.40.0, an optional `above`: a prompt size `tokens` and the five token prices past it
(`input`, `output`, `cacheWrite5m`, `cacheWrite1h`, `cacheRead`). `tokens` is above 0 and below `contextTokens`, and no
price of the step is lower than the model's own; else the catalog fails, naming the model and `above`."

## 2. The example and its rule

**Where.** `docs/guide/agents.md`, `The LLM section`: the TOML block "A catalog like the rustdoc example of
`LlmConfig`", and the bullets after it ("Give each model its highest price tier, …" and "Every request of the pinned
Claude Code asks `max_tokens` 128,000. …").

**Text.** In the TOML, after `[llm.models.claude-haiku-5-5]`'s `contextTokens = 1000000`, the line of the rustdoc
example:

```toml
above = { tokens = 100000, input = 0.5, output = 2.5, cacheWrite5m = 0.625, cacheWrite1h = 1, cacheRead = 0.05 }
```

Replace the rule bullet: "Give each model its prices, and a step (`above`) where its price rises past a prompt size,
as Claude Haiku 5.5's five times past 100,000 tokens; without a step, its highest tier, long context included, so the
door's count is not lower than the bill. The door counts each answer by its own prompt: its input, cache-write and
cache-read tokens together." The cut bullet: "… $10.56 a cut on `claude-opus-5-5` above, and $1.32 on
`claude-haiku-5-5`, whose context window is above its step, so a cut counts at the step's prices."

**Caveats.** A step needs the door image of 0.40.0 or later (section 5).

## 3. The budget

**Where.** `docs/guide/agents.md`, `The budget`: its first paragraph ("… priced by the request's `model`; …") and the
bullet **A cut**.

**Text.** First paragraph: "… priced by the request's `model`, at the step's prices when the answer's prompt, its
input, cache-write and cache-read tokens together, is above the model's `above.tokens` (from 0.40.0); a server-tool
request always at the model's own `serverToolRequest`; …". In **A cut**, after "the model's `contextTokens` as 1-hour
cache writes": "— on a model whose context window is above its step, at the step's prices, the worst case."

## 4. The door's file

**Where.** `docs/guide/agents.md`, `The run's door`, the paragraph on `/in/door.json` ("… `prices` per model, …").

**Text.** "`prices` per model, each with an optional `above` (from 0.40.0), written only when the model has a step". And
to the exit-2 sentence: "a step whose `tokens` is 0 or not below `contextTokens`, or with a price lower than the
model's own, exits 2 too. A door image older than 0.40.0 refuses a file with `above` and exits 2."

## 5. Versions and the upgrade note

**Where.** `docs/guide/agents.md`, `Versions` ("`AGENTS_VERSION` is 5 since 0.39.0, …"); `docs/architecture.md`, the
`cicada-agents` row ("… plus `AGENTS_VERSION`, 5 since 0.39.0"); `docs/how-to/upgrading.md`, a new `Upgrade to 0.40.0`
above `Upgrade to 0.39.0`.

**Text.** Versions: "`AGENTS_VERSION` is 6 since 0.40.0, which adds a model's step (`above`) to the resolved run's
prices, which a node of 0.39 refuses; 5 since 0.39.0, …", linking the upgrade to 0.40.0. Architecture: "6 since 0.40.0".

Upgrade to 0.40.0:

- No migration; the store schema, the HTTP API and the guarantees do not change. A model's prices may step up past a
  prompt size ([the LLM section]).
- **The agent types' contracts change once, in a rolling upgrade.** `AGENTS_VERSION` goes from 5 to 6, as a resolved
  run's prices can hold `above`, which a node of 0.39 refuses (its `ModelPrices` refuses a field it does not know). The
  run, container and door types' versions rise, and the nodes of 0.40.0 take them over once one has registered; the
  older nodes stop claiming them. Record the agent contract snapshots again with `CICADA_UPDATE_CONTRACTS=true`.
- **Move the door image before you give a model a step.** Point `llm.image` at the door image of 0.40.0 first: an older
  door refuses a `door.json` with `above` and exits 2, and the run ends `failed` with the reason `door` after the
  runner's 5-minute wait for its door. A section without a step writes no `above` and runs on older door images as
  before.
- **Check your prices.** A section that followed the old rule (each model's highest tier) still loads and counts high.
  Give Claude Haiku 5.5 its own prices and its step (the guide's example), and check every model against the current
  price list.
- **Rust code.** In `cicada-sandbox`, the door's `Price` has the field `above`: add `above: None` to a struct literal.
  `ModelPrices` gains `above` too, but it is `non_exhaustive`, so no code breaks; `ModelPrices::new` makes prices
  without a step, and `.above(PriceStep::new(…))` adds one.

## Blocking

None.

## Status

Ran: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p cicada-agents
--all-features`, `cargo test -p cicada-sandbox --all-features`, `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents
-p cicada-sandbox --no-deps`, `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill`, `openspec
validate door-price-tiers --strict`, and the E2E class `AgentRunDockerTest` (13 passed); all pass. All prose above is
proposed text; none of it is written yet.
