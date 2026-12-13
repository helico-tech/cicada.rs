Verdict: ready for tasks

## Blocking

None. One behaviour in one function (`ClaudeCodeParser::result`), well under 5 tasks; no guarantee, wire format or schema touched; `door-price-tiers` before and `door-without-llm-tools` after do not clash (shared crate only, so built in turn).

## Notes

1. Decision 2: do the check now, not in the build. The change loop holds the recording; summing the result line's `modelUsage` of run d takes a minute and removes the "build stops" path from the tasks. Write the numbers into the design. Also: `recording.md` does not name the folder; `recording-step.rs` does (`SCRATCH`).
2. In run d the side request was `claude-haiku-5-5` too (`recording.md`, run d), so the real `modelUsage` likely holds one model at 796, not 443 + 353. The two-model test still covers the sum; add a one-model case whose counts exceed `usage` (run d's shape), as that is the real case. The spec scenario's wording implies two models; fine as test input, but don't present it as what happened.
3. "When the result has `modelUsage`" has two readings for `{}`, `null` or a non-object. Say: an object with at least one model, else `usage`; a missing field in a model counts 0, as today.
4. The spec names the `usage` event only; the proposal also names `end.json`. Same value (`HarnessEnd.usage`), but name it, and assert `parser.end(..).usage` in the test as the existing test does.
5. Handoff: the sentence at `docs/guide/agents.md` 692-694 is named. Add a CHANGELOG line under 0.40.0 saying the counts rise for runs with side requests, since a host's dashboards will see it.

## Questions for the owner

None.

## Not checked

The raw recording of run d (not opened, as told): whether the result line's `modelUsage`, not only the session copy's `cost-state`, equals the door's counts. No build or tests run.
