# Design

`ClaudeCodeParser::result` (`crates/cicada-sandbox/src/claude_code.rs`) takes a run's token counts from the result's
`usage`, which covers Claude Code's main loop only, and its cost from `total_cost_usd`, which covers the whole run.
`sandbox-real-run` saw it on 2026-12-13: a run with a WebSearch, a side request, counted 443 output tokens there and
796 at the door, at the same cost. The result also has `modelUsage`, per model, with `inputTokens`, `outputTokens`,
`cacheReadInputTokens` and `cacheCreationInputTokens` (the recordings in `crates/cicada-sandbox/tests/recordings`).
Version: the unreleased 0.40.0; not breaking.

## Decisions

1. **The sum of `modelUsage`.** When the result's `modelUsage` is an object with at least one model, the parser sums
   each kind over its models, a missing field counting 0; otherwise (absent, `null`, `{}`, not an object) the result's
   `usage` as today (note 3). The event and `end.json` (the same `HarnessEnd.usage`) keep their fields. Not taken:
   writing the door's usage into the event, which mixes the door's count into the harness's own record and does not
   exist for a run without a door; naming the main loop's counts as such, which leaves a host two counts to tell apart.

2. **Checked against the recording** (by the change loop, round 1's note 1). The WebSearch run of `sandbox-real-run`
   (its scratch folder is `SCRATCH` in that change's `recording-step.rs`; outside the repository) has one model,
   `claude-haiku-5-5`, in the `modelUsage` of its session's `cost-state` record: 13,693 input, 796 output, 8,540
   cache-write and 68,475 cache-read tokens, one web search, $0.01351955; the door counted exactly the same, while the
   result's `usage` said 443 output tokens. The result line itself was not kept (the runner parses stdout); the
   recordings in the repository show its `modelUsage` with the same fields, which this change takes as the same
   counters.

3. **No models in the transcript.** The event keeps one set of counts; the door's usage, per model, is where a host
   sees which models a run used.

## Tests

`cicada-sandbox`: the parser on a result whose one model's `modelUsage` counts more than its `usage` (the real case),
on two models, and on `modelUsage` absent, `null` and `{}`; each asserts the `usage` event and `parser.end(..).usage`;
the recorded streams' `usage` events as recorded.

## Breakage

None in the wire: the counts of a run with side requests rise to what it used. A CHANGELOG line under 0.40.0: a run's
token counts rise for runs with side requests. Handoff: the agents guide's sentence on the `usage` event (about lines
692-694, added in 0.39.0's docs: "tokens cover Claude Code's main loop only") becomes that it covers the whole run.

## Design review

Round 1 (`run-usage-whole-run.design.1`, ready for tasks): no blocking findings. Notes taken: the check done by the
change loop (decision 2), a one-model case, the rule for an empty `modelUsage`, `end.json` in the spec and tests, and
the CHANGELOG line.
