# Design

`ClaudeCodeParser::result` (`crates/cicada-sandbox/src/claude_code.rs`) takes a run's token counts from the result's
`usage`, which covers Claude Code's main loop only, and its cost from `total_cost_usd`, which covers the whole run.
`sandbox-real-run` saw it on 2026-12-13: a run with a WebSearch, a side request, counted 443 output tokens there and
796 at the door, at the same cost. The result also has `modelUsage`, per model, with `inputTokens`, `outputTokens`,
`cacheReadInputTokens` and `cacheCreationInputTokens` (the recordings in `crates/cicada-sandbox/tests/recordings`).
Version: the unreleased 0.40.0; not breaking.

## Decisions

1. **The sum of `modelUsage`.** When the result has `modelUsage`, the parser sums each kind over its models; without
   it, the result's `usage` as today. The event and `end.json` keep their fields. Not taken: writing the door's usage
   into the event, which mixes the door's count into the harness's own record and does not exist for a run without a
   door; naming the main loop's counts as such, which leaves a host two counts to tell apart.

2. **Checked against the recording.** Before changing the parser, the builder sums `modelUsage` in the WebSearch run
   of `sandbox-real-run` (its scratch folder, which `openspec/changes/archive/2026-12-13-sandbox-real-run/recording.md`
   names; outside the repository, printing numbers only) and compares the sum with the door's counts there. If they
   differ, the build stops and reports. Without the recording, the build goes on and says so.

3. **No models in the transcript.** The event keeps one set of counts; the door's usage, per model, is where a host
   sees which models a run used.

## Tests

`cicada-sandbox`: the parser on a result with `modelUsage` of two models and on one without it; the recorded streams'
`usage` events (their `modelUsage` has one model, equal to `usage` there or not, as recorded).

## Breakage

None in the wire: the counts of a run with side requests rise to what it used. Handoff: the agents guide's sentence on
the `usage` event (added in 0.39.0's docs: "tokens cover Claude Code's main loop only") becomes that it covers the
whole run.
