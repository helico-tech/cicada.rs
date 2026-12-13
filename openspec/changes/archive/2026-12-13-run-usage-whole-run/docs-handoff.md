# Docs handoff for run-usage-whole-run

Version: 0.40.0, unreleased. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A Claude Code run's `usage` event in its transcript, and the `usage` of its end (`HarnessEnd::usage`, so
`/out/end.json` and the run's `RunEnd::usage`), now count the tokens of the whole run, as the cost already did.
`ClaudeCodeParser` (`crates/cicada-sandbox/src/claude_code.rs`) sums each kind of token over the models of the
result's `modelUsage`, which holds every request of the run, side requests such as WebSearch's included; when
`modelUsage` is absent, `null`, `{}` or not an object, it takes the result's `usage` as before, which covers Claude
Code's main loop only. The cost stays the result's `total_cost_usd`. No field, type or wire format changes: a run with
side requests counts more tokens than before, one without counts the same. The real case: a run with a WebSearch
counted 443 output tokens in `usage` and 796 at the door, at the same cost; it now counts 796 in both.

Proven by `the_counts_of_one_model_cover_the_side_requests`, `the_counts_of_two_models_are_summed` and
`without_model_usage_the_counts_are_the_main_loop` (`crates/cicada-sandbox/src/claude_code.rs`), each asserting the
event and `parser.end(..).usage`, and by the recorded streams in `crates/cicada-sandbox/tests/claude_code.rs`.

Also in this change, a test only: `an_answer_under_way_past_the_step_counts_its_input_at_the_step_for_the_budget`
(`crates/cicada-sandbox/tests/door.rs`) shows that the door's budget check during an answer counts that answer's
input at the model's step when its prompt is above the step's `tokens`. The agents guide already says each answer is
counted by its own prompt; nothing to add there unless the docs session wants the "cost so far" named.

## 1. `usage` covers the whole run

**Where.** `docs/guide/agents.md`, the list after "From 0.37.0 a run with a door also has what its door counted", the
`llm` item: the sentence "`usage`'s tokens are Claude Code's main loop only, while its cost is the whole run's: a side
request, such as WebSearch's, is in the cost but not in the tokens."
**Text.** Replace that sentence with: "From 0.40.0 `usage`'s tokens and cost both cover the whole run, side requests
such as WebSearch's included: the tokens are the sum over the models of Claude Code's `modelUsage`." Keep "`llm`
counts every request."
**Caveats.** `usage` and `llm` can still differ: `usage` is Claude Code's report, `llm` is the door's count, the one
the budget bounds, and it also counts cut answers. The runner in the agent image does the counting: a run on a
runner image before 0.40.0 still counts the main loop only, and a run ended before keeps its counts. A Claude Code
version whose result has no `modelUsage` still gives the main loop's counts. The event holds one set of counts; a host
that wants them per model reads `llm`.

## Blocking

None.

## Status

Checks are listed in the build report. All prose above is proposed text; none is written yet.
